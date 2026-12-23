//! Live updates over the app's broadcast connection (Reverb).
//!
//! Chat events broadcast on two kinds of private channel:
//!
//! - `chat.conversations.{id}.{version}`: new messages, reactions, read
//!   receipts and members joining or leaving. Only members may subscribe.
//! - `chat.participants.{kind}.{id}`, such as `chat.participants.user.42`:
//!   conversations someone was added to or removed from, for their inbox.
//!   Only that participant may subscribe. The kind and id are written with
//!   [`channel_segment`], so ids holding dots, colons or other characters
//!   channel names can't carry still get a channel; use
//!   [`participant_channel`] rather than building the name by hand.
//!
//! And one presence channel per conversation,
//! `chat.presence.{id}.{version}`, which tells members who else has the
//! conversation open, and carries typing indicators as client events
//! (whispers). Only members may join; each member's info is
//! `{ kind, id, details }`, with `details` from the
//! [`ParticipantDetails`](crate::ParticipantDetails) hook.
//!
//! `version` is the conversation's
//! [`channel_version`](crate::Conversation::channel_version). The broadcast
//! server checks who may listen only when they subscribe, and has no way to
//! cut one of them off later. So when someone leaves or is removed, the
//! version goes up, everything after that is broadcast on the new channels,
//! and only those who are still members may join them. It goes up when
//! someone joins too, unless `CHAT_NEW_MEMBERS_SEE_HISTORY` is on: a message
//! sent before that may be published after it, such as from a queue, and the
//! new member must not get it. The old channels carry
//! [`ParticipantsLeft`](crate::events::ParticipantsLeft) or
//! [`ParticipantsJoined`](crate::events::ParticipantsJoined), with the new
//! version, as their last event.
//!
//! Register the authorization handlers next to the app's own channels:
//!
//! ```ignore
//! .with_routing(|routing, _| {
//!     routing.channels(|channel| {
//!         musonza_chat::broadcasting::channels::<User>(channel);
//!     });
//! })
//! ```
//!
//! Set `CHAT_BROADCAST=false` to keep chat events off the broadcast
//! connection while the app broadcasts its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use laravel::auth::{Authenticatable, Authenticated};
use laravel::broadcast::{Broadcast, Channel, Channels, Member, PendingBroadcast};
use laravel::config::broadcasting::ConnectionConfig as BroadcastConnection;
use laravel::config::queue::ConnectionConfig as QueueConnection;
use laravel::prelude::*;
use serde::Serialize;
use tokio::sync::Semaphore;

use crate::models::{Conversation, Participant};
use crate::{ChatConfig, Messageable, ParticipantRef};

/// The pattern of a conversation's channel, without its `private-` prefix.
pub const CONVERSATION_CHANNEL: &str = "chat.conversations.{conversation}.{version}";

/// The pattern of a participant's own channel, without its `private-` prefix.
pub const PARTICIPANT_CHANNEL: &str = "chat.participants.{kind}.{id}";

/// The pattern of a conversation's presence channel, without its
/// `presence-` prefix.
pub const PRESENCE_CHANNEL: &str = "chat.presence.{conversation}.{version}";

/// The private channel for conversation `id`, at this
/// [`channel_version`](crate::Conversation::channel_version).
pub fn conversation_channel(id: i64, version: i64) -> laravel::Result<Channel> {
    Channel::private(format!("chat.conversations.{id}.{version}"))
}

/// The presence channel for conversation `id`, at this
/// [`channel_version`](crate::Conversation::channel_version).
pub fn presence_channel(id: i64, version: i64) -> laravel::Result<Channel> {
    Channel::presence(format!("chat.presence.{id}.{version}"))
}

/// The private channel of one participant, `chat.participants.{kind}.{id}`
/// with both parts written by [`channel_segment`]. `None` only for a
/// participant that can't be stored anyway (see [`ParticipantRef::is_valid`]).
pub fn participant_channel(who: &ParticipantRef) -> Option<Channel> {
    if !who.is_valid() {
        return None;
    }

    Channel::private(format!(
        "chat.participants.{}.{}",
        channel_segment(&who.kind),
        channel_segment(who.id.as_str())
    ))
    .ok()
}

/// The longest [`channel_segment`] before it is shortened to a hash, so a
/// participant channel stays within the 164 characters Pusher-protocol
/// servers allow.
const MAX_SEGMENT_CHARS: usize = 64;

/// One part of a channel name, such as a participant's kind or id, in the
/// characters channel names allow. ASCII letters, digits, `_`, `-`, `@`
/// and `,` are kept; any other byte becomes `=` and two uppercase hex
/// digits, so `ada.l@example.com` becomes `ada=2El@example=2Ecom`. A part
/// longer than 64 characters once written that way becomes `=H` and 32 hex
/// digits of its SHA-256, which no written-out part can be.
///
/// Clients that build a participant's channel name themselves must write
/// it the same way.
pub fn channel_segment(part: &str) -> String {
    let mut segment = String::with_capacity(part.len());

    for byte in part.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'@' | b',') {
            segment.push(char::from(byte));
        } else {
            segment.push_str(&format!("={byte:02X}"));
        }
    }

    if segment.len() <= MAX_SEGMENT_CHARS {
        return segment;
    }

    let mut hashed = crate::text::sha256_hex(part.as_bytes());
    hashed.truncate(32);
    format!("=H{hashed}")
}

/// Authorizes subscriptions to the chat channels for the user type `U`,
/// the same type passed to [`crate::http::routes`].
pub fn channels<U>(channel: &mut Channels)
where
    U: Authenticatable + Messageable,
{
    channel.private(CONVERSATION_CHANNEL, conversation::<U>);
    channel.private(PARTICIPANT_CHANNEL, participant::<U>);
    channel.presence(PRESENCE_CHANNEL, presence::<U>);
}

/// Whether `who` may subscribe to this version of a conversation's channels:
/// it is the current one, and they are a member.
async fn may_join(who: &impl Messageable, id: i64, version: i64) -> laravel::Result<bool> {
    // In one query, so both are from the same moment. With two, someone who
    // joins in between could pass for the version from before.
    let current = crate::tables::table(crate::tables::prefixed!("conversations"))
        .select(["id"])
        .filter(laravel::db::col("id").eq(id) & laravel::db::col("channel_version").eq(version));

    Participant::query()
        .filter(laravel::db::col("conversation_id").eq(current) & Participant::of(who))
        .use_write_connection()
        .exists()
        .await
}

/// Members of the conversation may listen to it. Anyone who has left can't
/// subscribe again.
async fn conversation<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, version)): Params<(i64, i64)>,
) -> laravel::Result<bool> {
    may_join(&user, id, version).await
}

/// Members of the conversation may join its presence channel. Others see
/// them as `{ kind, id, details }`, keyed by `kind:id`.
async fn presence<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((id, version)): Params<(i64, i64)>,
) -> laravel::Result<Option<Member>> {
    if !may_join(&user, id, version).await? {
        return Ok(None);
    }

    let who = user.participant_ref();
    let details = crate::participant_details([who.clone()])
        .await?
        .remove(&who);

    Ok(Some(Member::new(
        who.key(),
        serde_json::json!({ "kind": who.kind, "id": who.id, "details": details }),
    )?))
}

/// Only the participant themselves may listen to their own channel.
async fn participant<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params((kind, id)): Params<(String, String)>,
) -> bool {
    let me = user.participant_ref();

    channel_segment(&me.kind) == kind && channel_segment(me.id.as_str()) == id
}

/// The version of a conversation's channels to broadcast on now. Ask right
/// before broadcasting: a [`Conversation`] loaded earlier may still have one
/// from before someone was removed.
pub(crate) async fn channel_version(conversation_id: i64) -> laravel::Result<i64> {
    if !crate::events::broadcasting_enabled() {
        return Ok(0);
    }

    Ok(Conversation::current_channel_version(conversation_id)
        .await?
        .unwrap_or(0))
}

/// Dispatches a chat event, leaving out the browser tab that sent the
/// current request (its `X-Socket-ID` header), which already shows the
/// change. Outside a request, everyone receives it.
///
/// To Reverb, this publishes the event itself, from the code that made the
/// change, unless the app gave broadcasts a queue (see [`direct`]): a queued
/// broadcast is a job to store, claim and delete, and in a busy app they
/// pile up behind each other. It then dispatches the event for its
/// listeners only.
///
/// The change is already saved, so a broadcast that fails must not fail it,
/// nor keep the listeners, bots among them, from hearing of it. The
/// listeners' own errors are still returned.
pub(crate) async fn dispatch<E: Broadcast>(event: E) -> laravel::Result<()> {
    dispatch_to(event, Tabs::Others, None).await
}

/// Which browser tabs a broadcast reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tabs {
    /// All but the one that sent the current request.
    Others,
    /// That one too: it needs the event as much as the others.
    All,
}

impl Tabs {
    fn of<E: Broadcast>(self, event: E) -> PendingBroadcast<E> {
        let event = laravel::broadcast::event(event);

        match self {
            Self::Others => event.to_others(),
            Self::All => event,
        }
    }
}

/// [`dispatch`], once it is this message's `turn`. The turn ends when the
/// event is published, before its listeners run, since one of them may send
/// a message to the same conversation.
pub(crate) async fn dispatch_in_turn<E: Broadcast>(
    event: E,
    turn: Option<Turn>,
) -> laravel::Result<()> {
    dispatch_to(event, Tabs::Others, turn).await
}

async fn dispatch_to<E: Broadcast>(
    event: E,
    tabs: Tabs,
    turn: Option<Turn>,
) -> laravel::Result<()> {
    let Some(direct) = direct() else {
        drop(turn);
        return tabs.of(event).await;
    };

    if event.broadcast_when() {
        publish_after_commit(vec![Relay::of(&event)?], tabs, direct.or_queue).await?;
    }
    drop(turn);

    tabs.of(event)
        .via(direct.discard)
        .on_connection(direct.inline_queue)
        .await
}

/// [`dispatch`] for the event `with` makes, which lists `people` and goes to
/// each one's own channel. When they don't fit in one request to Reverb, it
/// is broadcast several times, each time with some of them, so everyone
/// still hears about themselves. Listeners get
/// the whole event once: it says itself, by [`fits_people`], that it isn't
/// to be broadcast as it is.
pub(crate) async fn dispatch_people<E: Broadcast>(
    people: &[ParticipantRef],
    with: impl Fn(Vec<ParticipantRef>) -> E,
) -> laravel::Result<()> {
    dispatch_people_to(people, Tabs::Others, with).await
}

/// [`dispatch_people`] for an event that says which channels to listen on
/// from now on, so it also goes to the tab that sent the request.
pub(crate) async fn dispatch_move<E: Broadcast>(
    people: &[ParticipantRef],
    with: impl Fn(Vec<ParticipantRef>) -> E,
) -> laravel::Result<()> {
    dispatch_people_to(people, Tabs::All, with).await
}

async fn dispatch_people_to<E: Broadcast>(
    people: &[ParticipantRef],
    tabs: Tabs,
    with: impl Fn(Vec<ParticipantRef>) -> E,
) -> laravel::Result<()> {
    let max = max_request_bytes();

    if crate::events::broadcasting_enabled() && !fit(people, max) {
        let relays = parts(people, max)
            .into_iter()
            .map(|people| Relay::of(&with(people.to_vec())))
            .collect::<laravel::Result<Vec<_>>>()?;

        if let Some(direct) = direct() {
            publish_after_commit(relays, tabs, direct.or_queue).await?;
        } else {
            for relay in relays {
                tabs.of(QueuedRelay { relay }).await?;
            }
        }
    }

    dispatch_to(with(people.to_vec()), tabs, None).await
}

/// The largest request to send to the broadcast connection, from
/// `CHAT_BROADCAST_MAX_BYTES`.
fn max_request_bytes() -> usize {
    let max = laravel::config()
        .get::<ChatConfig>()
        .map_or(10_000, |config| config.broadcast_max_bytes);

    match usize::try_from(max) {
        Ok(0) | Err(_) => usize::MAX,
        Ok(max) => max,
    }
}

/// Room for what else a request holds: the event's name, a conversation's
/// channel and id, and the socket id to leave out (at most 200 characters).
const REQUEST_OVERHEAD: usize = 500;

/// How long `value` is in a request to Reverb, which carries the payload as
/// a JSON string inside JSON, so its quotes and line breaks are escaped
/// twice.
fn encoded_len(value: &impl Serialize) -> usize {
    serde_json::to_string(value)
        .and_then(|json| serde_json::to_string(&json))
        .map_or(usize::MAX, |json| json.len())
}

/// Whether an event with this payload, on a conversation's channel, is small
/// enough for the broadcast connection to accept.
pub(crate) fn fits(payload: &serde_json::Value) -> bool {
    encoded_len(payload) <= max_request_bytes().saturating_sub(REQUEST_OVERHEAD)
}

/// Whether an event that lists `people`, and goes to each one's own channel,
/// is small enough for the broadcast connection to accept.
pub(crate) fn fits_people(people: &[ParticipantRef]) -> bool {
    fit(people, max_request_bytes())
}

fn fit(people: &[ParticipantRef], max: usize) -> bool {
    let size: usize = people.iter().map(person_len).sum();

    people.len() <= 1 || size <= max.saturating_sub(REQUEST_OVERHEAD)
}

/// What one person adds to a request: their entry in the payload, and the
/// name of their channel.
fn person_len(who: &ParticipantRef) -> usize {
    let channel = "\"private-chat.participants..\",".len()
        + channel_segment(&who.kind).len()
        + channel_segment(who.id.as_str()).len();

    encoded_len(who) + channel
}

/// The most people in one part of an event that is split. With the
/// conversation's channel, that makes the 100 channels Reverb takes at once.
const PART: usize = 99;

/// Splits `people` into groups that each fit in one request.
fn parts(people: &[ParticipantRef], max: usize) -> Vec<&[ParticipantRef]> {
    let room = max.saturating_sub(REQUEST_OVERHEAD);
    let mut parts = Vec::new();
    let (mut start, mut size) = (0, 0);

    for (index, who) in people.iter().enumerate() {
        let len = person_len(who);
        if index > start && (size + len > room || index - start == PART) {
            parts.push(&people[start..index]);
            (start, size) = (index, 0);
        }
        size += len;
    }
    if start < people.len() {
        parts.push(&people[start..]);
    }

    parts
}

/// How to publish without waiting for a queue worker.
struct Direct {
    /// The name of a connection that discards broadcasts, for dispatching an
    /// event to its listeners only.
    discard: String,
    /// The name of a `sync` queue connection. Even a broadcast to be
    /// discarded is a job, which would otherwise be stored for a worker.
    inline_queue: String,
    /// Whether a broadcast that fails goes to the app's queue, to be tried
    /// again, rather than being reported and dropped.
    or_queue: bool,
}

/// How to publish straight to Reverb. `None` when broadcasts go elsewhere,
/// when the app has taken away the connections this needs (`discard` and the
/// `sync` queue, which the framework defines), or when the app gave them a
/// queue, with `BROADCAST_QUEUE_CONNECTION` or `BROADCAST_QUEUE`, for a
/// worker to deliver them from. The `sync` queue has no worker, so that one
/// is direct too.
fn direct() -> Option<Direct> {
    let config = laravel::config();
    let broadcasting = &config.broadcasting;
    let is_sync = |queue: &String| {
        matches!(
            config.queue.connections.get(queue),
            Some(QueueConnection::Sync)
        )
    };

    if !matches!(
        broadcasting.connections.get(&broadcasting.default),
        Some(BroadcastConnection::Reverb(_))
    ) {
        return None;
    }

    let or_queue = match &broadcasting.queue_connection {
        Some(chosen) if is_sync(chosen) => false,
        Some(_) => return None,
        None if is_sync(&config.queue.default) => false,
        None if broadcasting.queue.is_some() => return None,
        None => true,
    };

    let (discard, _) = broadcasting
        .connections
        .iter()
        .find(|(_, connection)| matches!(connection, BroadcastConnection::Discard))?;
    let inline_queue = config.queue.connections.keys().find(|name| is_sync(name))?;

    Some(Direct {
        discard: discard.clone(),
        inline_queue: inline_queue.clone(),
        or_queue,
    })
}

/// How long to wait for Reverb before leaving a broadcast to the queue. The
/// framework's own limit is ten seconds, which is long for the person whose
/// request is waiting. If Reverb did take it after all, clients hear of it
/// twice, which they must allow for anyway.
const PATIENCE: Duration = Duration::from_secs(2);

/// Publishes these once the current transaction commits, each in as few
/// requests as Reverb allows (100 channels each), rather than one per
/// channel, so adding hundreds of members costs a handful of round trips.
///
/// When one fails, Reverb is likely down. With `or_queue`, that one and the
/// rest go to the queue, whose worker tries again for a while. Otherwise the
/// failure is reported, and the rest are left out.
async fn publish_after_commit(
    relays: Vec<Relay>,
    tabs: Tabs,
    or_queue: bool,
) -> laravel::Result<()> {
    laravel::db::after_commit(move || async move {
        let mut relays = relays.into_iter();

        while let Some(relay) = relays.next() {
            if !or_queue {
                if let Err(error) = tabs.of(relay).await {
                    laravel::report(error);
                    break;
                }
                continue;
            }

            let publish = tabs.of(relay.clone()).into_future();
            if matches!(tokio::time::timeout(PATIENCE, publish).await, Ok(Ok(()))) {
                continue;
            }

            for relay in std::iter::once(relay).chain(relays) {
                if let Err(error) = tabs.of(QueuedRelay { relay }).await {
                    laravel::report(error);
                    break;
                }
            }
            break;
        }

        Ok(())
    })
    .await
}

/// A chat event's broadcast, published on its own, without the queue, so the
/// event can then be dispatched to its listeners without publishing it again.
#[derive(Debug, Clone, laravel::event::Event)]
#[event(broadcast(immediately))]
struct Relay {
    #[event(skip)]
    channels: Vec<Channel>,
    #[event(skip)]
    name: String,
    #[event(skip)]
    payload: serde_json::Value,
}

impl Relay {
    fn of(event: &impl Broadcast) -> laravel::Result<Self> {
        Ok(Self {
            channels: event.broadcast_on()?,
            name: event.broadcast_as().to_owned(),
            payload: event.broadcast_with()?,
        })
    }
}

impl Broadcast for Relay {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(self.channels.clone())
    }

    fn broadcast_as(&self) -> &str {
        &self.name
    }

    fn broadcast_with(&self) -> laravel::Result<serde_json::Value> {
        Ok(self.payload.clone())
    }
}

/// A [`Relay`] that a queue worker publishes.
#[derive(Debug, Clone, laravel::event::Event)]
#[event(broadcast)]
struct QueuedRelay {
    #[event(skip)]
    relay: Relay,
}

impl Broadcast for QueuedRelay {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        self.relay.broadcast_on()
    }

    fn broadcast_as(&self) -> &str {
        self.relay.broadcast_as()
    }

    fn broadcast_with(&self) -> laravel::Result<serde_json::Value> {
        self.relay.broadcast_with()
    }
}

/// The newest [`Turn`] taken in each conversation that has one.
#[derive(Clone, Default)]
pub(crate) struct Turns(Arc<Mutex<HashMap<i64, Arc<Semaphore>>>>);

impl Turns {
    /// Takes the next turn in a conversation. Call it once the message is
    /// inserted and before that commits, or turns won't be in the order of
    /// the messages' ids.
    pub(crate) fn take(&self, conversation_id: i64) -> Turn {
        let done = Arc::new(Semaphore::new(0));
        let before = self.newest().insert(conversation_id, Arc::clone(&done));

        Turn {
            turns: self.clone(),
            conversation_id,
            before,
            done,
        }
    }

    fn newest(&self) -> MutexGuard<'_, HashMap<i64, Arc<Semaphore>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The longest a message waits for the ones before it to be published.
const TURN_PATIENCE: Duration = Duration::from_secs(1);

/// A message's place among those being published in its conversation.
///
/// Messages get their ids one at a time, under a lock on the conversation,
/// but are published after the lock is gone, so a message could overtake one
/// with a lower id. A turn taken while holding the lock keeps their order:
/// [`wait`](Self::wait) for the one before to end, then publish. Dropping
/// the turn ends it, also when the message was rolled back or its request
/// was cancelled.
///
/// This holds among the messages one process sends. Two servers can still
/// publish out of order, so clients sort messages by id.
pub(crate) struct Turn {
    turns: Turns,
    conversation_id: i64,
    before: Option<Arc<Semaphore>>,
    /// Never has a permit. It is closed when the turn ends.
    done: Arc<Semaphore>,
}

impl Turn {
    /// Waits until the message before is published, or for a second: a slow
    /// Reverb must not make everyone in a busy conversation wait for all
    /// those ahead of them.
    pub(crate) async fn wait(&mut self) {
        if let Some(before) = self.before.take() {
            let _ = tokio::time::timeout(TURN_PATIENCE, before.acquire()).await;
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.done.close();

        let mut newest = self.turns.newest();
        if newest
            .get(&self.conversation_id)
            .is_some_and(|newest| Arc::ptr_eq(newest, &self.done))
        {
            newest.remove(&self.conversation_id);
        }
    }
}

/// Whether an `X-Socket-ID` value is well formed (`digits.digits`), as the
/// framework requires. The HTTP routes check it before changing anything,
/// so a bad header can't fail a broadcast after the change has committed.
pub(crate) fn valid_socket_id(socket: &str) -> bool {
    socket.len() <= 200
        && socket.split_once('.').is_some_and(|(left, right)| {
            !left.is_empty()
                && !right.is_empty()
                && left.bytes().all(|byte| byte.is_ascii_digit())
                && right.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Whether publishing a message now would write text that the database keeps
/// encrypted to the app's log: new apps start with `BROADCAST_CONNECTION=log`,
/// which logs each broadcast rather than sending it to anyone.
pub(crate) fn would_log_encrypted_text() -> bool {
    let broadcasting = &laravel::config().broadcasting;

    crate::events::encrypting()
        && matches!(
            broadcasting.connections.get(&broadcasting.default),
            Some(BroadcastConnection::Log)
        )
}

/// Publishes a message that isn't an event on a conversation's channel,
/// straight away rather than through the queue, such as a bot's streamed
/// reply. Nothing is sent when `CHAT_BROADCAST` is off. A failed publish is
/// reported rather than returned: a live preview is never worth failing
/// the work it previews.
pub(crate) async fn publish_now(conversation_id: i64, name: &str, payload: impl Serialize + Send) {
    if !crate::events::broadcasting_enabled() || would_log_encrypted_text() {
        return;
    }

    // Asked each time, so a reply that streams for a while stops reaching
    // someone who is removed meanwhile.
    let sent = async {
        let version = channel_version(conversation_id).await?;
        let channel = conversation_channel(conversation_id, version)?;
        laravel::broadcast::private(channel.name())
            .send_now(name.to_owned(), payload)
            .await
    };

    if let Err(error) = sent.await {
        laravel::report(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The size of the request that would tell `people` about an event.
    fn request_len(people: &[ParticipantRef]) -> usize {
        let channels: Vec<String> =
            std::iter::once(format!("private-chat.conversations.{0}.{0}", i64::MAX))
                .chain(people.iter().map(|who| {
                    format!(
                        "private-chat.participants.{}.{}",
                        channel_segment(&who.kind),
                        channel_segment(who.id.as_str())
                    )
                }))
                .collect();
        let payload = serde_json::json!({ "conversation_id": i64::MAX, "participants": people });

        serde_json::json!({
            "name": "ParticipantsMentioned",
            "channels": channels,
            "data": payload.to_string(),
            "socket_id": "1".repeat(200),
        })
        .to_string()
        .len()
    }

    #[test]
    fn parts_hold_everyone_once_and_fit_in_a_request() {
        let ids: [fn(usize) -> String; 4] = [
            |n| n.to_string(),
            |n| format!("0195f3a2-7c1e-7d5b-9b1a-{n:012}"),
            |n| format!("\"quoted\\{n}\"@example.com"),
            |n| format!("{n}{}", "é".repeat(180)),
        ];

        for id in ids {
            for count in [1, 2, 99, 100, 150, 500] {
                let people: Vec<ParticipantRef> = (0..count)
                    .map(|n| ParticipantRef::new("user", id(n)))
                    .collect();
                let parts = parts(&people, 10_000);

                assert_eq!(parts.concat(), people);
                for part in &parts {
                    assert!(part.len() <= PART);
                    assert!(request_len(part) <= 10_000, "{}", request_len(part));
                }
                if fit(&people, 10_000) {
                    assert!(request_len(&people) <= 10_000);
                }
            }
        }
    }

    #[tokio::test]
    async fn turns_end_in_the_order_they_were_taken() {
        let turns = Turns::default();
        let mut first = turns.take(1);
        let mut second = turns.take(1);
        let mut third = turns.take(1);
        // Another conversation doesn't wait for this one.
        turns.take(2).wait().await;

        first.wait().await;
        let early = tokio::time::timeout(Duration::from_millis(20), second.wait()).await;
        assert!(early.is_err(), "the first turn hasn't ended");

        // Rolled back or cancelled: the third still gets its turn.
        drop(first);
        drop(second);
        tokio::time::timeout(Duration::from_millis(500), third.wait())
            .await
            .expect("the turns before have ended");

        drop(third);
        assert!(turns.newest().is_empty());
    }

    #[test]
    fn without_a_limit_everyone_fits() {
        let people: Vec<ParticipantRef> =
            (0..5_000).map(|n| ParticipantRef::new("user", n)).collect();

        assert!(fit(&people, usize::MAX));
        assert!(!fit(&people, 10_000));
    }
}
