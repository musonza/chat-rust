use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::tables::with_table_name;
use crate::{Messageable, ParticipantRef};

macro_rules! reaction {
    ($table:tt) => {
        /// One participant's reaction to a message, such as an emoji. Each
        /// participant can leave each reaction once per message.
        #[model(table = $table)]
        pub struct Reaction {
            /// Primary key.
            pub id: i64,
            /// The message reacted to.
            pub message_id: i64,
            /// The model type of the participant who reacted, as in [`ParticipantRef::kind`].
            pub messageable_type: String,
            /// The participant's key, as in [`ParticipantRef::id`].
            pub messageable_id: String,
            /// The reaction, 1 to 50 characters, usually an emoji.
            pub reaction: String,
            /// When the row was created.
            pub created_at: Timestamp,
            /// When the row last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table_name!("reactions", reaction);

impl Reaction {
    /// Who reacted.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id.as_str())
    }

    /// Reactions left by `who`.
    pub fn by(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Reaction::messageable_type.eq(who.kind) & Reaction::messageable_id.eq(who.id.as_str())
    }
}
