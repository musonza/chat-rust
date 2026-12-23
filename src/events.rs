//! Events the package dispatches after each change is committed. Listen to
//! them in the application, and subscribe to them in the browser: the ones
//! below that say where they broadcast go out over the app's broadcast
//! connection (Reverb), on the private channels in [`crate::broadcasting`].

use laravel::broadcast::{Broadcast, Channel};
use laravel::event::Event;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::Value;

use crate::broadcasting::{conversation_channel, fits, fits_people, participant_channel};
use crate::models::{Attachment, Message};
use crate::{ChatConfig, ParticipantRef};

/// Whether chat events broadcast at all, from `CHAT_BROADCAST`.
pub(crate) fn broadcasting_enabled() -> bool {
    laravel::config()
        .get::<ChatConfig>()
        .is_none_or(|config| config.broadcast)
}

/// Whether message bodies are encrypted at rest, from `CHAT_ENCRYPT_MESSAGES`.
pub(crate) fn encrypting() -> bool {
    laravel::config()
        .get::<ChatConfig>()
        .is_some_and(|config| config.encrypt_messages)
}

/// A conversation's channel, plus the personal channel of each of `people`.
fn conversation_and_people(
    conversation_id: i64,
    channel_version: i64,
    people: &[ParticipantRef],
) -> laravel::Result<Vec<Channel>> {
    let mut channels = vec![conversation_channel(conversation_id, channel_version)?];
    channels.extend(people.iter().filter_map(participant_channel));

    Ok(channels)
}

/// Not broadcast: [`ParticipantsJoined`] follows it and reaches every member.
#[derive(Debug, Clone, Event)]
pub struct ConversationStarted {
    /// The new conversation.
    pub conversation_id: i64,
}

/// Broadcast on the conversation's channel and on each new member's own
/// channel, so their inbox learns about a conversation they can now open.
///
/// Unless new members see the history, the conversation moves to new
/// channels, as for [`ParticipantsLeft`]: a message from before they joined
/// may still be on its way, and must not reach them.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct ParticipantsJoined {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// Who joined.
    pub participants: Vec<ParticipantRef>,
    /// The version of the conversation's channels from now on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    pub channel_version: i64,
    /// The version it is broadcast on, where the members still are. The same
    /// as `channel_version` when the conversation didn't move.
    #[event(skip)]
    pub previous_channel_version: i64,
}

impl Broadcast for ParticipantsJoined {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        conversation_and_people(
            self.conversation_id,
            self.previous_channel_version,
            &self.participants,
        )
    }

    /// Off when there are too many people for one request to Reverb: it is
    /// then broadcast in parts, by `dispatch_people`.
    fn broadcast_when(&self) -> bool {
        broadcasting_enabled() && fits_people(&self.participants)
    }
}

/// Broadcast on the conversation's channel and on each removed member's own
/// channel, to every tab, the one that asked for it included.
///
/// The broadcast server can't cut off a subscription, so the conversation
/// moves to new channels instead, which only those who are still members may
/// join: this tells them the new `channel_version`.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct ParticipantsLeft {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// Who left or was removed. Empty when a member was
    /// [anonymized](crate::participants::anonymize): the conversation still
    /// moves, so whoever that was hears nothing more.
    pub participants: Vec<ParticipantRef>,
    /// The version of the conversation's channels from now on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    pub channel_version: i64,
    /// The version it is broadcast on, where the members still are. The same
    /// as `channel_version` when the conversation didn't move.
    #[event(skip)]
    pub previous_channel_version: i64,
}

impl Broadcast for ParticipantsLeft {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        conversation_and_people(
            self.conversation_id,
            self.previous_channel_version,
            &self.participants,
        )
    }

    /// Off when there are too many people for one request to Reverb: it is
    /// then broadcast in parts, by `dispatch_people`.
    fn broadcast_when(&self) -> bool {
        broadcasting_enabled() && fits_people(&self.participants)
    }
}

/// The conversation was renamed or its data replaced. Broadcast on the
/// conversation's channel, with the conversation as it now is, so open pages
/// and inboxes can show the new name.
#[derive(Debug, Clone, Event, Serialize)]
#[event(broadcast)]
pub struct ConversationUpdated {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The conversation's name now.
    pub name: Option<String>,
    /// The conversation's data now.
    pub data: Option<Value>,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    #[serde(skip)]
    pub channel_version: i64,
}

impl Broadcast for ConversationUpdated {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }

    /// Without `data`, and with `truncated: true`, when that makes it too
    /// large for the broadcast connection.
    fn broadcast_with(&self) -> laravel::Result<Value> {
        let mut payload = serde_json::to_value(self)?;

        if !fits(&payload) {
            payload["data"] = Value::Null;
            payload["truncated"] = Value::Bool(true);
        }

        Ok(payload)
    }
}

/// An admin changed a member's role. Broadcast on the conversation's channel.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct ParticipantRoleChanged {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// Whose role changed.
    pub participant: ParticipantRef,
    /// The new role, `admin` or `member`.
    pub role: String,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for ParticipantRoleChanged {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel, with the whole message so pages
/// can show it without fetching it. Reverb refuses requests over 10,000
/// bytes, so a message too long for that goes out shortened, with
/// `truncated: true`; see `CHAT_BROADCAST_MAX_BYTES`.
///
/// Broadcasts go to the queue when the app gave them one, or when Reverb is
/// down. With `CHAT_ENCRYPT_MESSAGES` on, this one never does, so the plain
/// text never lands in the jobs table. If publishing it fails, the error is
/// reported and the send still succeeds; clients see the message when they
/// next load the conversation.
#[derive(Debug, Clone, Event, Serialize)]
#[event(broadcast)]
pub struct MessageSent {
    /// The conversation the message was sent in.
    pub conversation_id: i64,
    /// The new message's id.
    pub message_id: i64,
    /// Who sent it.
    pub sender: ParticipantRef,
    /// The message, with its body as plain text.
    pub message: Message,
    /// The files sent with it, without links: links expire, so clients ask
    /// for the message (or the download route) when they show a file.
    pub attachments: Vec<Attachment>,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    #[serde(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageSent {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    /// Off when encrypting, since the message is then published without the queue.
    fn broadcast_when(&self) -> bool {
        broadcasting_enabled() && !encrypting()
    }

    /// Shortened, with `truncated: true`, when the message is too long for
    /// the broadcast connection.
    fn broadcast_with(&self) -> laravel::Result<Value> {
        message_payload(self)
    }
}

impl MessageSent {
    /// Publishes the event without the queue, when bodies are encrypted at
    /// rest. A failed publish is reported rather than returned, since the
    /// message is already saved.
    pub(crate) async fn publish_now(&self) {
        if !broadcasting_enabled()
            || !encrypting()
            || crate::broadcasting::would_log_encrypted_text()
        {
            return;
        }

        let sent = async {
            let channel = conversation_channel(self.conversation_id, self.channel_version)?;
            laravel::broadcast::private(channel.name())
                .send_now(self.broadcast_as().to_owned(), self.broadcast_with()?)
                .to_others()
                .await
        };

        if let Err(error) = sent.await {
            laravel::report(error);
        }
    }
}

/// How much of a message that is too long to broadcast is sent anyway, in
/// characters, for clients to show until they have loaded the rest.
const PREVIEW_CHARS: usize = 1_000;

/// The payload of an event that carries a whole `message`. When that is more
/// than the broadcast connection accepts, it has the start of the body, no
/// `data`, no `attachments` unless they fit, and `truncated: true`, so
/// clients know to load the message.
pub(crate) fn message_payload(event: &impl Serialize) -> laravel::Result<Value> {
    let mut payload = serde_json::to_value(event)?;
    if fits(&payload) {
        return Ok(payload);
    }

    let body = payload["message"]["body"].as_str().unwrap_or_default();
    let preview: String = body.chars().take(PREVIEW_CHARS).collect();
    payload["message"]["body"] = preview.into();
    payload["message"]["data"] = Value::Null;
    payload["truncated"] = Value::Bool(true);

    if !fits(&payload) && payload.get("attachments").is_some() {
        payload["attachments"] = Value::Array(Vec::new());
    }

    Ok(payload)
}

/// The sender edited a message. Broadcast on the conversation's channel as
/// `{ conversation_id, message_id }`, without the text: some members may not
/// be allowed to see the message, such as those who joined after it. Clients
/// that show it load it again.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageEdited {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// The message after the edit, with its body as plain text. Only for
    /// listeners: it isn't broadcast.
    #[event(skip)]
    pub message: Message,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageEdited {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// The sender unsent a message for everyone. Broadcast on the
/// conversation's channel; clients replace the message with a placeholder.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageUnsent {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// Who unsent it: the sender.
    pub by: ParticipantRef,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageUnsent {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// A moderator removed a message with [`Message::remove`](crate::Message::remove).
/// Broadcast on the conversation's channel; clients replace the message
/// with a placeholder, as for [`MessageUnsent`]. It doesn't say who removed
/// it: the application knows that where it calls `remove`.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageRemoved {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageRemoved {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// A read receipt: `by` has read everything up to `last_read_message_id`.
/// Broadcast on the conversation's channel. Sending a message also moves the
/// sender's read position, without a separate receipt.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessagesRead {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// Who read the messages.
    pub by: ParticipantRef,
    /// The newest message they have now read.
    pub last_read_message_id: i64,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessagesRead {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageReactionAdded {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// The reaction, such as an emoji.
    pub reaction: String,
    /// Who reacted.
    pub by: ParticipantRef,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageReactionAdded {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageReactionRemoved {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// The reaction, such as an emoji.
    pub reaction: String,
    /// Who took the reaction back.
    pub by: ParticipantRef,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageReactionRemoved {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// `participant` deleted a message for themselves. Only they stop seeing it,
/// so it broadcasts on their own channel, reaching their other devices, and
/// not on the conversation's.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageDeletedForParticipant {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// Who deleted it.
    pub participant: ParticipantRef,
}

impl Broadcast for MessageDeletedForParticipant {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(participant_channel(&self.participant).into_iter().collect())
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// `participant` undid deleting a message for themselves. Broadcast on their
/// own channel, like [`MessageDeletedForParticipant`].
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageRestoredForParticipant {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// Who restored it.
    pub participant: ParticipantRef,
}

impl Broadcast for MessageRestoredForParticipant {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(participant_channel(&self.participant).into_iter().collect())
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// `by` reported a message. Listen to this to alert moderators. Not
/// broadcast, so other members don't learn who reported what.
#[derive(Debug, Clone, Event)]
pub struct MessageFlagged {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// Who flagged it.
    pub by: ParticipantRef,
    /// The reason they gave, if any.
    pub reason: Option<String>,
}

/// `by` withdrew their report of a message. Not broadcast.
#[derive(Debug, Clone, Event)]
pub struct MessageUnflagged {
    /// The conversation it happened in.
    pub conversation_id: i64,
    /// The message it is about.
    pub message_id: i64,
    /// Who withdrew the flag.
    pub by: ParticipantRef,
}

/// `by` pinned a message for everyone in the conversation. Broadcast on the
/// conversation's channel.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessagePinned {
    /// The conversation the message is in.
    pub conversation_id: i64,
    /// The message.
    pub message_id: i64,
    /// Who did it.
    pub by: ParticipantRef,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessagePinned {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// `by` unpinned a message. Broadcast on the conversation's channel. Unsending
/// a pinned message unpins it without this event; [`MessageUnsent`] covers it.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageUnpinned {
    /// The conversation the message is in.
    pub conversation_id: i64,
    /// The message.
    pub message_id: i64,
    /// Who did it.
    pub by: ParticipantRef,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for MessageUnpinned {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// A message mentioned these participants. Broadcast on each one's own
/// channel, so their app can badge the conversation even when it isn't open.
/// The message itself arrives with [`MessageSent`].
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct ParticipantsMentioned {
    /// The conversation the message is in.
    pub conversation_id: i64,
    /// The message that mentions them.
    pub message_id: i64,
    /// Who sent the message.
    pub by: ParticipantRef,
    /// Who the message mentions.
    pub participants: Vec<ParticipantRef>,
}

impl Broadcast for ParticipantsMentioned {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(self
            .participants
            .iter()
            .filter_map(participant_channel)
            .collect())
    }

    /// Off when there are too many people for one request to Reverb: it is
    /// then broadcast in parts, by `dispatch_people`.
    fn broadcast_when(&self) -> bool {
        broadcasting_enabled() && !self.participants.is_empty() && fits_people(&self.participants)
    }
}

/// Someone started or stopped typing in a conversation. Broadcast at once,
/// without the queue, on the conversation's channel, leaving out the tab
/// that sent it. Open pages show "is typing", and inboxes, which listen on
/// every conversation's channel, can show it in the list.
///
/// Clients send `typing: true` every few seconds while someone types, and
/// treat an indicator they haven't heard about for a while as stopped, so
/// a closed tab doesn't leave it on.
#[derive(Debug, Clone, Event)]
#[event(broadcast(immediately))]
pub struct ParticipantTyping {
    /// The conversation they are typing in.
    pub conversation_id: i64,
    /// Who is typing.
    pub participant: ParticipantRef,
    /// `true` while they type, `false` once they stop or send.
    pub typing: bool,
    /// Which of the conversation's channels it is broadcast on; see
    /// [`Conversation::channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub channel_version: i64,
}

impl Broadcast for ParticipantTyping {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(
            self.conversation_id,
            self.channel_version,
        )?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Someone came online or went offline. Broadcast at once, without the
/// queue, on the channel of every conversation they are in, so everyone who
/// shares one with them can update a green dot or a "last seen" line.
///
/// Nothing is broadcast when someone simply stops sending heartbeats, such
/// as when their laptop sleeps: clients treat them as offline once
/// `online_until` passes.
#[derive(Debug, Clone, Event)]
#[event(broadcast(immediately))]
pub struct PresenceChanged {
    /// Whose presence changed.
    pub participant: ParticipantRef,
    /// Whether they are online now.
    pub online: bool,
    /// When they were last seen.
    pub last_seen_at: Timestamp,
    /// When they stop counting as online without another heartbeat.
    pub online_until: Timestamp,
    /// The conversations it is broadcast on, every one they are in, each as
    /// its id and [`channel_version`](crate::Conversation::channel_version).
    #[event(skip)]
    pub conversations: Vec<(i64, i64)>,
}

impl Broadcast for PresenceChanged {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        self.conversations
            .iter()
            .map(|(id, version)| conversation_channel(*id, *version))
            .collect()
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled() && !self.conversations.is_empty()
    }
}
