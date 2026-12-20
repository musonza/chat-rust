use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::{Messageable, ParticipantRef};

/// One participant's report of a message, with an optional reason.
#[model(table = "chat_message_flags")]
pub struct MessageFlag {
    pub id: i64,
    pub message_id: i64,
    pub messageable_type: String,
    pub messageable_id: i64,
    pub reason: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl MessageFlag {
    /// Who reported the message.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id)
    }

    /// Flags raised by `who`.
    pub fn by(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        MessageFlag::messageable_type.eq(who.kind) & MessageFlag::messageable_id.eq(who.id)
    }
}
