//! Events the package dispatches after each change is committed. Listen to
//! them in the application, or broadcast them to browsers.

use laravel::event::Event;

use crate::ParticipantRef;

#[derive(Debug, Clone, Event)]
pub struct ConversationStarted {
    pub conversation_id: i64,
}

#[derive(Debug, Clone, Event)]
pub struct ParticipantsJoined {
    pub conversation_id: i64,
    pub participants: Vec<ParticipantRef>,
}

#[derive(Debug, Clone, Event)]
pub struct ParticipantsLeft {
    pub conversation_id: i64,
    pub participants: Vec<ParticipantRef>,
}

#[derive(Debug, Clone, Event)]
pub struct MessageSent {
    pub conversation_id: i64,
    pub message_id: i64,
    pub sender: ParticipantRef,
}

#[derive(Debug, Clone, Event)]
pub struct MessageReactionAdded {
    pub conversation_id: i64,
    pub message_id: i64,
    pub reaction: String,
    pub by: ParticipantRef,
}

#[derive(Debug, Clone, Event)]
pub struct MessageReactionRemoved {
    pub conversation_id: i64,
    pub message_id: i64,
    pub reaction: String,
    pub by: ParticipantRef,
}

/// `participant` deleted a message for themselves. Only they stop seeing it,
/// so broadcast this to their own devices, not to the conversation.
#[derive(Debug, Clone, Event)]
pub struct MessageDeletedForParticipant {
    pub conversation_id: i64,
    pub message_id: i64,
    pub participant: ParticipantRef,
}

/// `by` reported a message. Listen to this to alert moderators.
#[derive(Debug, Clone, Event)]
pub struct MessageFlagged {
    pub conversation_id: i64,
    pub message_id: i64,
    pub by: ParticipantRef,
    pub reason: Option<String>,
}

/// `by` withdrew their report of a message.
#[derive(Debug, Clone, Event)]
pub struct MessageUnflagged {
    pub conversation_id: i64,
    pub message_id: i64,
    pub by: ParticipantRef,
}
