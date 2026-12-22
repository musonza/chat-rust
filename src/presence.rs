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
//! channel of every conversation the person is in. People only learn the
//! presence of those they share a conversation with: [`presence_of`] and
//! [`contacts_presence`] leave everyone else out.

use std::collections::{BTreeSet, HashMap};

use laravel::db::{self, Condition};
use laravel::model::{FoundOrCreated, create, update};
use laravel::time::{SignedDuration, Timestamp};
use serde::Serialize;

use crate::events::PresenceChanged;
use crate::models::{Participant, Presence};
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

/// Broadcasts a change of presence on every conversation `row`'s person is
/// in. A failed publish is reported rather than returned: presence is a
/// hint, never worth failing the request that changed it.
async fn announce(row: &Presence, online: bool) -> laravel::Result<()> {
    let conversation_ids = Participant::query()
        .filter(Participant::of(&row.who()))
        .pluck(Participant::conversation_id)
        .await?;

    let event = PresenceChanged {
        participant: row.who(),
        online,
        last_seen_at: row.last_seen_at,
        online_until: row.online_until,
        conversation_ids,
    };

    if let Err(error) = laravel::broadcast::event(event).to_others().await {
        laravel::report(error);
    }

    Ok(())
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
    let contacts = contacts_among(&viewer, Some(Participant::of_any(&asked))).await?;

    let visible = asked
        .into_iter()
        .filter(|who| *who == viewer || contacts.contains(who));

    statuses(visible).await
}

/// The presence of everyone `viewer` shares a conversation with, online
/// people first, then by most recently seen.
pub async fn contacts_presence(viewer: &impl Messageable) -> laravel::Result<Vec<PresenceStatus>> {
    let viewer = viewer.participant_ref();
    let contacts = contacts_among(&viewer, None).await?;
    let mut list: Vec<PresenceStatus> = statuses(contacts).await?.into_values().collect();

    list.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then(b.last_seen_at.cmp(&a.last_seen_at))
            .then(a.participant.cmp(&b.participant))
    });

    Ok(list)
}

#[derive(Debug, db::FromRow)]
struct WhoRow {
    messageable_type: String,
    messageable_id: String,
}

/// Those who match `people` and share a conversation with `viewer`, without
/// `viewer`, in one query. `None` means everyone.
async fn contacts_among(
    viewer: &ParticipantRef,
    people: Option<Condition>,
) -> laravel::Result<BTreeSet<ParticipantRef>> {
    let shared = db::table("chat_participants")
        .select(["conversation_id"])
        .filter(
            db::col("messageable_type").eq(viewer.kind.as_str())
                & db::col("messageable_id").eq(viewer.id.as_str()),
        );
    let mut condition = db::col("conversation_id").is_in(shared);
    if let Some(people) = people {
        condition &= people;
    }

    let rows: Vec<WhoRow> = db::table("chat_participants")
        .select(["messageable_type", "messageable_id"])
        .distinct()
        .filter(condition)
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| ParticipantRef::new(row.messageable_type, row.messageable_id))
        .filter(|who| who != viewer)
        .collect())
}

/// The status of each of `people`, one query per participant kind.
pub(crate) async fn statuses(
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
