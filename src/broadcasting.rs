//! Live updates over the app's broadcast connection (Reverb).
//!
//! Chat events broadcast on two kinds of private channel:
//!
//! - `chat.conversations.{id}`: new messages, reactions, read receipts and
//!   members joining or leaving. Only members may subscribe.
//! - `chat.participants.{kind}.{id}`, such as `chat.participants.user.42`:
//!   conversations someone was added to or removed from, for their inbox.
//!   Only that participant may subscribe.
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
use crate::{Messageable, ParticipantRef};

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

/// The private channel of one participant. `None` when the participant's
/// kind has characters a channel name can't hold; keep kinds to ASCII
/// letters, digits, `_` and `-`.
pub fn participant_channel(who: &ParticipantRef) -> Option<Channel> {
    let valid = !who.kind.is_empty()
        && who
            .kind
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');

    valid
        .then(|| Channel::private(format!("chat.participants.{}.{}", who.kind, who.id)).ok())
        .flatten()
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
    Params((kind, id)): Params<(String, i64)>,
) -> bool {
    user.participant_ref() == ParticipantRef::new(kind, id)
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
        let channels = event.broadcast_on()?;
        let name = event.broadcast_as().to_owned();
        let payload = event.broadcast_with()?;

        laravel::db::after_commit(move || async move {
            if let Err(error) = publish_to_others(channels, name, payload).await {
                laravel::report(error);
            }

            Ok(())
        })
        .await?;
    }

    laravel::broadcast::event(event)
        .to_others()
        .via(discard)
        .await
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

/// Publishes one event's payload to all of its channels in as few requests
/// as Reverb allows (100 channels each), rather than one per channel, so
/// adding hundreds of members costs a handful of round trips.
async fn publish_to_others(
    channels: Vec<Channel>,
    name: String,
    payload: serde_json::Value,
) -> laravel::Result<()> {
    laravel::broadcast::event(Relay {
        channels,
        name,
        payload,
    })
    .to_others()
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
