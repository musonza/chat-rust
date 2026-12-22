use laravel::db::Condition;
use laravel::model::model;
use laravel::time::Timestamp;

use crate::tables::with_table_name;
use crate::{Messageable, ParticipantRef};

macro_rules! presence {
    ($table:tt) => {
        /// When a participant was last seen, across all their conversations. One row
        /// per participant, kept by [`crate::presence`].
        #[model(table = $table)]
        pub struct Presence {
            /// The row's id.
            pub id: i64,
            /// The participant's type, as in [`ParticipantRef::kind`].
            pub messageable_type: String,
            /// The participant's id.
            pub messageable_id: String,
            /// Their latest heartbeat, or when they went offline.
            pub last_seen_at: Timestamp,
            /// They count as online until this moment.
            pub online_until: Timestamp,
            /// When the row was created.
            pub created_at: Timestamp,
            /// When the row was last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table_name!("presences", presence);

impl Presence {
    /// Who the row is about.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id.as_str())
    }

    /// The row of `who`.
    pub fn of(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Presence::messageable_type.eq(who.kind) & Presence::messageable_id.eq(who.id.as_str())
    }

    /// Whether they count as online right now.
    pub fn is_online(&self) -> bool {
        self.online_until > laravel::now().timestamp()
    }
}
