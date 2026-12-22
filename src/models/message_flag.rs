use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::tables::with_table_name;
use crate::{Messageable, ParticipantRef};

macro_rules! message_flag {
    ($table:tt) => {
        /// One participant's report of a message, with an optional reason.
        #[model(table = $table)]
        pub struct MessageFlag {
            /// Primary key.
            pub id: i64,
            /// The reported message.
            pub message_id: i64,
            /// The model type of the participant who flagged it, as in [`ParticipantRef::kind`].
            pub messageable_type: String,
            /// The participant's key, as in [`ParticipantRef::id`].
            pub messageable_id: String,
            /// Why they flagged it, up to 500 characters.
            pub reason: Option<String>,
            /// When the row was created.
            pub created_at: Timestamp,
            /// When the row last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table_name!("message_flags", message_flag);

impl MessageFlag {
    /// Who reported the message.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id.as_str())
    }

    /// Flags raised by `who`.
    pub fn by(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        MessageFlag::messageable_type.eq(who.kind) & MessageFlag::messageable_id.eq(who.id.as_str())
    }
}
