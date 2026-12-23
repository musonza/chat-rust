//! Who is online, and when everyone else was last seen.
//!
//! A per-conversation presence channel (see [`crate::broadcasting`]) shows
//! who has one conversation open right now. This module answers a wider
//! question: is someone using the app at all, and if not, when did they
//! last? Each open app sends a [`heartbeat`] about every half
//! `CHAT_ONLINE_SECONDS`; someone counts as online until that long after
//! their latest one, or until they [`go_offline`].
//!
//! Coming online and going offline broadcast [`PresenceChanged`] on the
//! channel of every conversation the person is in, through the queue for
//! someone in more than 100. People only learn the
//! presence of those they share a conversation with: [`presence_of`] and
//! [`contacts_presence`] leave everyone else out.

use std::collections::{BTreeSet, HashMap};

use laravel::db::{self, Condition};
use laravel::model::{FoundOrCreated, create, update};
use laravel::queue::{Queueable, job};
use laravel::time::{SignedDuration, Timestamp};
use serde::Serialize;

use crate::events::PresenceChanged;
use crate::models::{Participant, Presence};
use crate::tables::{self, Sql, prefixed};
use crate::{ChatConfig, Messageable, ParticipantRef};

/// What others see of one person's presence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PresenceStatus {
    /// Who.
    pub participant: ParticipantRef,
    /// Whether they are online now.
    pub online: bool,
    /// When they were last seen. `None` if they have never sent a heartbeat.
    pub last_seen_at: Option<Timestamp>,
    /// When they stop counting as online without another heartbeat. `None`
    /// if they have never sent one. Clients can show them as offline once
    /// it passes, without asking again.
    pub online_until: Option<Timestamp>,
}

impl PresenceStatus {
    fn from_row(row: &Presence) -> Self {
        Self {
            participant: row.who(),
            online: row.is_online(),
            last_seen_at: Some(row.last_seen_at),
            online_until: Some(row.online_until),
        }
    }

    fn never_seen(who: ParticipantRef) -> Self {
        Self {
            participant: who,
            online: false,
            last_seen_at: None,
            online_until: None,
        }
    }
}

fn online_window() -> SignedDuration {
    let seconds = laravel::config()
        .get::<ChatConfig>()
        .map_or(60, |config| config.online_seconds)
        .clamp(1, 86_400);

    SignedDuration::from_secs(seconds as i64)
}

/// Records that `who` is using the app now, and keeps them online for
/// another `CHAT_ONLINE_SECONDS`. When they weren't online, broadcasts
/// [`PresenceChanged`] to everyone they share a conversation with. Returns
/// their status.
pub async fn heartbeat(who: &impl Messageable) -> laravel::Result<PresenceStatus> {
    let who = who.participant_ref();
    let now = laravel::now().timestamp();
    let until = now + online_window();

    let found = Presence::first_or_create(
        Presence::of(&who),
        create!(Presence {
            messageable_type: who.kind.as_str(),
            messageable_id: who.id.to_string(),
            last_seen_at: now,
            online_until: until,
        }),
    )
    .found_or_created()
    .await?;

    let (row, came_online) = match found {
        FoundOrCreated::Created(row) => (row, true),
        FoundOrCreated::Found(mut row) => {
            let was_online = row.is_online();
            update!(row {
                last_seen_at: now,
                online_until: until,
            })
            .await?;
            (row, !was_online)
        }
    };

    if came_online {
        announce(&row, true).await?;
    }

    Ok(PresenceStatus::from_row(&row))
}

/// Marks `who` offline now, such as when they sign out or close the app,
/// and broadcasts [`PresenceChanged`] if they were online. Their last-seen
/// time becomes now.
pub async fn go_offline(who: &impl Messageable) -> laravel::Result<()> {
    let who = who.participant_ref();
    let Some(mut row) = Presence::query().filter(Presence::of(&who)).first().await? else {
        return Ok(());
    };

    if !row.is_online() {
        return Ok(());
    }

    let now = laravel::now().timestamp();
    update!(row {
        last_seen_at: now,
        online_until: now,
    })
    .await?;

    announce(&row, false).await
}

/// Someone in more conversations than this has their presence published by a
/// queued job. Reverb takes 100 channels per request, so this many are one
/// round trip.
const PUBLISH_NOW: usize = 100;

/// Broadcasts a change of presence on every conversation `row`'s person is
/// in: straight away for most people, through the queue for someone in very
/// many, so their heartbeat doesn't wait for it.
async fn announce(row: &Presence, online: bool) -> laravel::Result<()> {
    if !crate::events::broadcasting_enabled() {
        return publish(row, online, Vec::new()).await;
    }

    let conversations = conversations_of(&row.who()).await?;

    if conversations.len() > PUBLISH_NOW {
        let participant = row.who();
        return laravel::queue::dispatch(PublishPresence {
            participant,
            online,
        })
        .await
        .map(drop);
    }

    publish(row, online, conversations).await
}

#[derive(Debug, db::FromRow)]
struct ChannelRow {
    id: i64,
    channel_version: i64,
}

/// The id and channel version of every conversation `who` is in.
async fn conversations_of(who: &ParticipantRef) -> laravel::Result<Vec<(i64, i64)>> {
    let theirs = tables::table(prefixed!("participants"))
        .select(["conversation_id"])
        .filter(
            db::col("messageable_type").eq(who.kind.as_str())
                & db::col("messageable_id").eq(who.id.as_str()),
        );
    let rows: Vec<ChannelRow> = tables::table(prefixed!("conversations"))
        .select(["id", "channel_version"])
        .filter(db::col("id").is_in(theirs))
        .order_by("id")
        .use_write_connection()
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| (row.id, row.channel_version))
        .collect())
}

/// Broadcasts on the given conversations. A failed publish is reported
/// rather than returned: presence is a hint, never worth failing the request
/// that changed it.
async fn publish(
    row: &Presence,
    online: bool,
    conversations: Vec<(i64, i64)>,
) -> laravel::Result<()> {
    let event = PresenceChanged {
        participant: row.who(),
        online,
        last_seen_at: row.last_seen_at,
        online_until: row.online_until,
        conversations,
    };

    if let Err(error) = laravel::broadcast::event(event).to_others().await {
        laravel::report(error);
    }

    Ok(())
}

/// Publishes the presence of someone in very many conversations.
#[derive(Debug, Queueable)]
pub(crate) struct PublishPresence {
    participant: ParticipantRef,
    online: bool,
}

#[job(name = "musonza_chat.publish_presence", tries = 1)]
impl PublishPresence {
    async fn handle(self) -> laravel::Result<()> {
        let Some(row) = Presence::query()
            .filter(Presence::of(&self.participant))
            .first()
            .await?
        else {
            return Ok(());
        };

        // They came or went again while this waited; a later job says so.
        if row.is_online() != self.online {
            return Ok(());
        }

        let conversations = conversations_of(&self.participant).await?;

        publish(&row, self.online, conversations).await
    }
}

/// The presence of each of `people` that `viewer` shares a conversation
/// with, keyed by who they are. Anyone else is left out, so a viewer can't
/// learn when strangers are online. `viewer` may ask about themselves.
pub async fn presence_of(
    viewer: &impl Messageable,
    people: impl IntoIterator<Item = ParticipantRef>,
) -> laravel::Result<HashMap<ParticipantRef, PresenceStatus>> {
    let viewer = viewer.participant_ref();
    let asked: BTreeSet<ParticipantRef> = people.into_iter().collect();
    // Only the people asked about, however many contacts the viewer has.
    let contacts = contacts_among(&viewer, Participant::of_any(&asked)).await?;

    let visible = asked
        .into_iter()
        .filter(|who| *who == viewer || contacts.contains(who));

    statuses(visible).await
}

/// The presence of up to `limit` of the people `viewer` shares a
/// conversation with: online people first, then by most recently seen, then
/// those who were never seen.
pub async fn contacts_presence(
    viewer: &impl Messageable,
    limit: u64,
) -> laravel::Result<Vec<PresenceStatus>> {
    let viewer = viewer.participant_ref();
    let conversation_ids = Participant::query()
        .filter(Participant::of(&viewer))
        .pluck(Participant::conversation_id)
        .await?;

    members_presence(conversation_ids, Some(&viewer), limit).await
}

#[derive(Debug, db::FromRow)]
struct SeenRow {
    messageable_type: String,
    messageable_id: String,
    last_seen_at: Timestamp,
    online_until: Timestamp,
}

/// The presence of up to `limit` members of these conversations, without
/// `leave_out`, in the order of [`contacts_presence`].
pub(crate) async fn members_presence(
    conversation_ids: Vec<i64>,
    leave_out: Option<&ParticipantRef>,
    limit: u64,
) -> laravel::Result<Vec<PresenceStatus>> {
    if conversation_ids.is_empty() {
        return Ok(Vec::new());
    }

    let now = laravel::now().timestamp();
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    // No participant has an empty kind and id.
    let (kind, id) = leave_out.map_or(("", ""), |who| (who.kind.as_str(), who.id.as_str()));

    let seen = Sql::new(
        "SELECT s.messageable_type, s.messageable_id, s.last_seen_at, s.online_until
         FROM chat_presences s
         WHERE EXISTS (
             SELECT 1 FROM chat_participants p
             WHERE p.messageable_type = s.messageable_type
               AND p.messageable_id = s.messageable_id
               AND p.conversation_id IN ({...conversation_ids}))
           AND NOT (s.messageable_type = {kind} AND s.messageable_id = {id})
         ORDER BY CASE WHEN s.online_until > {now} THEN 0 ELSE 1 END,
                  s.last_seen_at DESC, s.messageable_type, s.messageable_id
         LIMIT {limit}",
    )
    .bind_list("conversation_ids", conversation_ids.iter().copied())
    .bind("kind", kind)
    .bind("id", id)
    .bind("now", now)
    .bind("limit", limit)
    .query()?
    .select_as::<SeenRow>()
    .await?;

    let mut list: Vec<PresenceStatus> = seen
        .into_iter()
        .map(|row| PresenceStatus {
            participant: ParticipantRef::new(row.messageable_type, row.messageable_id),
            online: row.online_until > now,
            last_seen_at: Some(row.last_seen_at),
            online_until: Some(row.online_until),
        })
        .collect();

    let room = limit - list.len() as i64;
    if room > 0 {
        let never_seen = Sql::new(
            "SELECT DISTINCT p.messageable_type, p.messageable_id
             FROM chat_participants p
             WHERE p.conversation_id IN ({...conversation_ids})
               AND NOT (p.messageable_type = {kind} AND p.messageable_id = {id})
               AND NOT EXISTS (
                 SELECT 1 FROM chat_presences s
                 WHERE s.messageable_type = p.messageable_type
                   AND s.messageable_id = p.messageable_id)
             ORDER BY p.messageable_type, p.messageable_id
             LIMIT {room}",
        )
        .bind_list("conversation_ids", conversation_ids.iter().copied())
        .bind("kind", kind)
        .bind("id", id)
        .bind("room", room)
        .query()?
        .select_as::<WhoRow>()
        .await?;
        list.extend(never_seen.into_iter().map(|row| {
            PresenceStatus::never_seen(ParticipantRef::new(
                row.messageable_type,
                row.messageable_id,
            ))
        }));
    }

    Ok(list)
}

#[derive(Debug, db::FromRow)]
struct WhoRow {
    messageable_type: String,
    messageable_id: String,
}

/// Those who match `people` and share a conversation with `viewer`, without
/// `viewer`, in one query.
async fn contacts_among(
    viewer: &ParticipantRef,
    people: Condition,
) -> laravel::Result<BTreeSet<ParticipantRef>> {
    let shared = tables::table(prefixed!("participants"))
        .select(["conversation_id"])
        .filter(
            db::col("messageable_type").eq(viewer.kind.as_str())
                & db::col("messageable_id").eq(viewer.id.as_str()),
        );

    let rows: Vec<WhoRow> = tables::table(prefixed!("participants"))
        .select(["messageable_type", "messageable_id"])
        .distinct()
        .filter(db::col("conversation_id").is_in(shared) & people)
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| ParticipantRef::new(row.messageable_type, row.messageable_id))
        .filter(|who| who != viewer)
        .collect())
}

/// The status of each of `people`, one query per participant kind.
async fn statuses(
    people: impl IntoIterator<Item = ParticipantRef>,
) -> laravel::Result<HashMap<ParticipantRef, PresenceStatus>> {
    let mut by_kind: HashMap<String, Vec<String>> = HashMap::new();
    let mut result = HashMap::new();

    for who in people {
        by_kind
            .entry(who.kind.clone())
            .or_default()
            .push(who.id.to_string());
        result.insert(who.clone(), PresenceStatus::never_seen(who));
    }

    for (kind, ids) in by_kind {
        let rows = Presence::query()
            .filter(Presence::messageable_type.eq(kind) & Presence::messageable_id.is_in(ids))
            .get()
            .await?;

        for row in rows {
            let status = PresenceStatus::from_row(&row);
            result.insert(status.participant.clone(), status);
        }
    }

    Ok(result)
}
