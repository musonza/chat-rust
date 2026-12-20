use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::{Messageable, ParticipantRef};

/// A message one participant deleted for themselves. Other participants
/// still see it.
#[model(table = "chat_message_deletions")]
pub struct MessageDeletion {
    pub id: i64,
    pub message_id: i64,
    pub messageable_type: String,
    pub messageable_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl MessageDeletion {
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id)
    }

    /// Deletions made by `who`.
    pub fn by(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        MessageDeletion::messageable_type.eq(who.kind) & MessageDeletion::messageable_id.eq(who.id)
    }
}
