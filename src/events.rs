//! Events the package dispatches after each change is committed. Listen to
//! them in the application, and subscribe to them in the browser: the ones
//! below that say where they broadcast go out over the app's broadcast
//! connection (Reverb), on the private channels in [`crate::broadcasting`].

use laravel::broadcast::{Broadcast, Channel};
use laravel::event::Event;

use crate::broadcasting::{conversation_channel, participant_channel};
use crate::models::Message;
use crate::{ChatConfig, ParticipantRef};

/// Whether chat events broadcast at all, from `CHAT_BROADCAST`.
fn broadcasting_enabled() -> bool {
    laravel::config()
        .get::<ChatConfig>()
        .is_none_or(|config| config.broadcast)
}

/// A conversation's channel, plus the personal channel of each of `people`.
fn conversation_and_people(
    conversation_id: i64,
    people: &[ParticipantRef],
) -> laravel::Result<Vec<Channel>> {
    let mut channels = vec![conversation_channel(conversation_id)?];
    channels.extend(people.iter().filter_map(participant_channel));

    Ok(channels)
}

/// Not broadcast: [`ParticipantsJoined`] follows it and reaches every member.
#[derive(Debug, Clone, Event)]
pub struct ConversationStarted {
    pub conversation_id: i64,
}

/// Broadcast on the conversation's channel and on each new member's own
/// channel, so their inbox learns about a conversation they can now open.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct ParticipantsJoined {
    pub conversation_id: i64,
    pub participants: Vec<ParticipantRef>,
}

impl Broadcast for ParticipantsJoined {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        conversation_and_people(self.conversation_id, &self.participants)
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel and on each removed member's own
/// channel. A removed member's open page should leave the conversation's
/// channel when it sees this, since an existing subscription isn't cut off.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct ParticipantsLeft {
    pub conversation_id: i64,
    pub participants: Vec<ParticipantRef>,
}

impl Broadcast for ParticipantsLeft {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        conversation_and_people(self.conversation_id, &self.participants)
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel, with the whole message so pages
/// can show it without fetching it.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageSent {
    pub conversation_id: i64,
    pub message_id: i64,
    pub sender: ParticipantRef,
    pub message: Message,
}

impl Broadcast for MessageSent {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(self.conversation_id)?])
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
    pub conversation_id: i64,
    pub by: ParticipantRef,
    pub last_read_message_id: i64,
}

impl Broadcast for MessagesRead {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(self.conversation_id)?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageReactionAdded {
    pub conversation_id: i64,
    pub message_id: i64,
    pub reaction: String,
    pub by: ParticipantRef,
}

impl Broadcast for MessageReactionAdded {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(self.conversation_id)?])
    }

    fn broadcast_when(&self) -> bool {
        broadcasting_enabled()
    }
}

/// Broadcast on the conversation's channel.
#[derive(Debug, Clone, Event)]
#[event(broadcast)]
pub struct MessageReactionRemoved {
    pub conversation_id: i64,
    pub message_id: i64,
    pub reaction: String,
    pub by: ParticipantRef,
}

impl Broadcast for MessageReactionRemoved {
    fn broadcast_on(&self) -> laravel::Result<Vec<Channel>> {
        Ok(vec![conversation_channel(self.conversation_id)?])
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
    pub conversation_id: i64,
    pub message_id: i64,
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
    pub conversation_id: i64,
    pub message_id: i64,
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
    pub conversation_id: i64,
    pub message_id: i64,
    pub by: ParticipantRef,
    pub reason: Option<String>,
}

/// `by` withdrew their report of a message. Not broadcast.
#[derive(Debug, Clone, Event)]
pub struct MessageUnflagged {
    pub conversation_id: i64,
    pub message_id: i64,
    pub by: ParticipantRef,
}
