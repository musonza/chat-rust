//! Live updates over the app's broadcast connection (Reverb).
//!
//! Chat events broadcast on two kinds of private channel:
//!
//! - `chat.conversations.{id}`: new messages, reactions, read receipts and
//!   members joining or leaving. Only members may subscribe.
//! - `chat.participants.{kind}.{id}`, such as `chat.participants.user.42`:
//!   conversations someone was added to or removed from, for their inbox.
//!   Only that participant may subscribe. The kind and id are written with
//!   [`channel_segment`], so ids holding dots, colons or other characters
//!   channel names can't carry still get a channel; use
//!   [`participant_channel`] rather than building the name by hand.
//!
//! And one presence channel per conversation, `chat.presence.{id}`, which
//! tells members who else has the conversation open, and carries typing
//! indicators as client events (whispers). Only members may join; each
//! member's info is `{ kind, id, details }`, with `details` from the
//! [`ParticipantDetails`](crate::ParticipantDetails) hook.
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

use laravel::auth::{Authenticatable, Authenticated};
use laravel::broadcast::{Broadcast, Channel, Channels, Member};
use laravel::config::broadcasting::ConnectionConfig as BroadcastConnection;
use laravel::config::queue::ConnectionConfig as QueueConnection;
use laravel::prelude::*;
use serde::Serialize;

use crate::models::Participant;
use crate::{ChatConfig, Messageable, ParticipantRef};

/// The pattern of a conversation's channel, without its `private-` prefix.
pub const CONVERSATION_CHANNEL: &str = "chat.conversations.{conversation}";

/// The pattern of a participant's own channel, without its `private-` prefix.
pub const PARTICIPANT_CHANNEL: &str = "chat.participants.{kind}.{id}";

/// The pattern of a conversation's presence channel, without its
/// `presence-` prefix.
pub const PRESENCE_CHANNEL: &str = "chat.presence.{conversation}";

/// The private channel for conversation `id`.
pub fn conversation_channel(id: i64) -> laravel::Result<Channel> {
    Channel::private(format!("chat.conversations.{id}"))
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

/// Members of the conversation may listen to it. Anyone who has left can't
/// subscribe again.
async fn conversation<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<bool> {
    Participant::query()
        .filter(Participant::conversation_id.eq(id) & Participant::of(&user))
        .exists()
        .await
}

/// Members of the conversation may join its presence channel. Others see
/// them as `{ kind, id, details }`, keyed by `kind:id`.
async fn presence<U: Authenticatable + Messageable>(
    Authenticated(user): Authenticated<U>,
    Params(id): Params<i64>,
) -> laravel::Result<Option<Member>> {
    let member = Participant::query()
        .filter(Participant::conversation_id.eq(id) & Participant::of(&user))
        .exists()
        .await?;

    if !member {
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

/// Dispatches a chat event, leaving out the browser tab that sent the
/// current request (its `X-Socket-ID` header), which already shows the
/// change. Outside a request, everyone receives it.
///
/// The change is already saved, so a broadcast that fails must not fail it.
/// The framework publishes before it runs an event's listeners, and on the
/// `sync` queue a failed publish is the dispatch's error, which would also
/// skip the listeners, bots among them. So in that setup this publishes the
/// event itself, reports a failure, and dispatches the event for its
/// listeners only. Their errors are still returned.
pub(crate) async fn dispatch<E: Broadcast>(event: E) -> laravel::Result<()> {
    let Some(discard) = inline_reverb() else {
        return laravel::broadcast::event(event).to_others().await;
    };

    if event.broadcast_when() {
        publish_after_commit(vec![Relay::of(&event)?]).await?;
    }

    laravel::broadcast::event(event)
        .to_others()
        .via(discard)
        .await
}

/// [`dispatch`] for the event `with` makes, which lists `people` and goes to
/// each one's own channel. When they don't fit in one request to Reverb, it
/// is broadcast several times, each time with some of them, so everyone still hears about themselves. Listeners get
/// the whole event once: it says itself, by [`fits_people`], that it isn't
/// to be broadcast as it is.
pub(crate) async fn dispatch_people<E: Broadcast>(
    people: &[ParticipantRef],
    with: impl Fn(Vec<ParticipantRef>) -> E,
) -> laravel::Result<()> {
    let max = max_request_bytes();

    if crate::events::broadcasting_enabled() && !fit(people, max) {
        let relays = parts(people, max)
            .into_iter()
            .map(|people| Relay::of(&with(people.to_vec())))
            .collect::<laravel::Result<Vec<_>>>()?;

        if inline_reverb().is_some() {
            publish_after_commit(relays).await?;
        } else {
            for relay in relays {
                laravel::broadcast::event(relay).to_others().await?;
            }
        }
    }

    dispatch(with(people.to_vec())).await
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

/// When broadcasts go to Reverb from the code that causes them, because
/// their queue connection is `sync`, the name of a connection that discards
/// broadcasts. `None` when a worker delivers them, or nothing is sent.
fn inline_reverb() -> Option<String> {
    let config = laravel::config();
    let broadcasting = &config.broadcasting;
    let queue = broadcasting
        .queue_connection
        .as_ref()
        .unwrap_or(&config.queue.default);

    let inline = matches!(
        broadcasting.connections.get(&broadcasting.default),
        Some(BroadcastConnection::Reverb(_))
    ) && matches!(
        config.queue.connections.get(queue),
        Some(QueueConnection::Sync)
    );
    if !inline {
        return None;
    }

    broadcasting
        .connections
        .iter()
        .find(|(_, connection)| matches!(connection, BroadcastConnection::Discard))
        .map(|(name, _)| name.clone())
}

/// Publishes these once the current transaction commits, each in as few
/// requests as Reverb allows (100 channels each), rather than one per
/// channel, so adding hundreds of members costs a handful of round trips. A
/// failure is reported, and the rest are left out: Reverb is likely down.
async fn publish_after_commit(relays: Vec<Relay>) -> laravel::Result<()> {
    laravel::db::after_commit(move || async move {
        for relay in relays {
            if let Err(error) = laravel::broadcast::event(relay).to_others().await {
                laravel::report(error);
                break;
            }
        }

        Ok(())
    })
    .await
}

/// A chat event's broadcast, published on its own so the event can then be
/// dispatched to its listeners without publishing it again.
#[derive(Debug, Clone, laravel::event::Event)]
#[event(broadcast)]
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

/// Publishes a message that isn't an event on a conversation's channel,
/// straight away rather than through the queue, such as a bot's streamed
/// reply. Nothing is sent when `CHAT_BROADCAST` is off. A failed publish is
/// reported rather than returned: a live preview is never worth failing
/// the work it previews.
pub(crate) async fn publish_now(conversation_id: i64, name: &str, payload: impl Serialize + Send) {
    if !crate::events::broadcasting_enabled() {
        return;
    }

    let sent = laravel::broadcast::private(format!("chat.conversations.{conversation_id}"))
        .send_now(name.to_owned(), payload)
        .await;

    if let Err(error) = sent {
        laravel::report(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The size of the request that would tell `people` about an event.
    fn request_len(people: &[ParticipantRef]) -> usize {
        let channels: Vec<String> =
            std::iter::once(format!("private-chat.conversations.{}", i64::MAX))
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

    #[test]
    fn without_a_limit_everyone_fits() {
        let people: Vec<ParticipantRef> =
            (0..5_000).map(|n| ParticipantRef::new("user", n)).collect();

        assert!(fit(&people, usize::MAX));
        assert!(!fit(&people, 10_000));
    }
}
