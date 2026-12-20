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
