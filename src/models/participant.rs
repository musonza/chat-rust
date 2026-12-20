use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::{Messageable, ParticipantRef, Role};

/// One member's place in one conversation, with their own read position,
/// cleared history and archive state.
#[model(table = "chat_participants")]
pub struct Participant {
    pub id: i64,
    pub conversation_id: i64,
    pub messageable_type: String,
    pub messageable_id: i64,
    #[default]
    pub role: String,
    pub last_read_message_id: Option<i64>,
    pub cleared_through_message_id: Option<i64>,
    pub archived_at: Option<Timestamp>,
    pub settings: Option<serde_json::Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Participant {
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id)
    }

    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin.as_str()
    }

    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }

    /// Rows that belong to `who`, in any conversation.
    pub fn of(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Participant::messageable_type.eq(who.kind) & Participant::messageable_id.eq(who.id)
    }
}
