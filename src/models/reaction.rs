use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::{Messageable, ParticipantRef};

#[model(table = "chat_reactions")]
pub struct Reaction {
    pub id: i64,
    pub message_id: i64,
    pub messageable_type: String,
    pub messageable_id: i64,
    pub reaction: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Reaction {
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id)
    }

    /// Reactions left by `who`.
    pub fn by(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Reaction::messageable_type.eq(who.kind) & Reaction::messageable_id.eq(who.id)
    }
}
