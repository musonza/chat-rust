use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::tables::with_table_name;
use crate::{Messageable, ParticipantRef};

macro_rules! message_deletion {
    ($table:tt) => {
        /// A message one participant deleted for themselves. Other participants
        /// still see it.
        #[model(table = $table)]
        pub struct MessageDeletion {
            /// Primary key.
            pub id: i64,
            /// The deleted message.
            pub message_id: i64,
            /// The model type of the participant who deleted it, as in [`ParticipantRef::kind`].
            pub messageable_type: String,
            /// The participant's key, as in [`ParticipantRef::id`].
            pub messageable_id: String,
            /// When the row was created.
            pub created_at: Timestamp,
            /// When the row last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table_name!("message_deletions", message_deletion);

impl MessageDeletion {
    /// Who deleted the message.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id.as_str())
    }

    /// Deletions made by `who`.
    pub fn by(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        MessageDeletion::messageable_type.eq(who.kind)
            & MessageDeletion::messageable_id.eq(who.id.as_str())
    }
}
