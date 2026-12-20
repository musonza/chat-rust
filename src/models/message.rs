use laravel::model::model;
use laravel::time::Timestamp;

use crate::ParticipantRef;

#[model(table = "chat_messages")]
pub struct Message {
    pub id: i64,
    pub conversation_id: i64,
    pub sender_type: String,
    pub sender_id: i64,
    /// The message type, such as `text` or `image`.
    #[column("type")]
    #[default]
    pub kind: String,
    pub body: String,
    pub data: Option<serde_json::Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Message {
    pub fn sender(&self) -> ParticipantRef {
        ParticipantRef::new(self.sender_type.clone(), self.sender_id)
    }

    pub fn is_from(&self, who: &impl crate::Messageable) -> bool {
        self.sender() == who.participant_ref()
    }
}
