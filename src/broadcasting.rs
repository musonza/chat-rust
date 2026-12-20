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
use laravel::broadcast::{Channel, Channels};
use laravel::prelude::*;

use crate::models::Participant;
use crate::{Messageable, ParticipantRef};

/// The pattern of a conversation's channel, without its `private-` prefix.
pub const CONVERSATION_CHANNEL: &str = "chat.conversations.{conversation}";

/// The pattern of a participant's own channel, without its `private-` prefix.
pub const PARTICIPANT_CHANNEL: &str = "chat.participants.{kind}.{id}";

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
pub(crate) async fn dispatch<E: laravel::broadcast::Broadcast>(event: E) -> laravel::Result<()> {
    laravel::broadcast::event(event).to_others().await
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
