use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::{Messageable, ParticipantRef, Role};

/// One member's place in one conversation, with their own read position,
/// cleared history and archive state.
#[model(table = "chat_participants")]
pub struct Participant {
    /// Primary key.
    pub id: i64,
    /// The conversation this membership is in.
    pub conversation_id: i64,
    /// The model type of the member, as in [`ParticipantRef::kind`].
    pub messageable_type: String,
    /// The participant's key, as in [`ParticipantRef::id`].
    pub messageable_id: i64,
    /// `member` or `admin`; see [`Role`] and [`Participant::is_admin`].
    #[default]
    pub role: String,
    /// The newest message this member has read, or `None` if they have read
    /// nothing. Every message after it counts as unread.
    pub last_read_message_id: Option<i64>,
    /// Set when the member clears their history: they no longer see this
    /// message or any before it.
    pub cleared_through_message_id: Option<i64>,
    /// When the member archived the conversation. It stays archived until they unarchive it.
    pub archived_at: Option<Timestamp>,
    /// Free-form per-member JSON, such as notification preferences.
    pub settings: Option<serde_json::Value>,
    /// When the member joined.
    pub created_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

impl Participant {
    /// Who this member is.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id)
    }

    /// Whether the member is an admin of the conversation.
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin.as_str()
    }

    /// Whether the member has archived the conversation.
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }

    /// Rows that belong to `who`, in any conversation.
    pub fn of(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Participant::messageable_type.eq(who.kind) & Participant::messageable_id.eq(who.id)
    }
}
