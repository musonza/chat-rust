use std::collections::{BTreeMap, HashSet};

use laravel::db::{Condition, values};
use laravel::model::{model, update};
use laravel::time::Timestamp;

use crate::tables::with_table;
use crate::{ChatError, Messageable, ParticipantRef, Role};

macro_rules! participant {
    ($($options:tt)*) => {
        /// One member's place in one conversation, with their own read position,
        /// cleared history and archive state.
        #[model($($options)*)]
        pub struct Participant {
            /// Primary key.
            pub id: i64,
            /// The conversation this membership is in.
            pub conversation_id: i64,
            /// The model type of the member, as in [`ParticipantRef::kind`].
            pub messageable_type: String,
            /// The participant's key, as in [`ParticipantRef::id`].
            pub messageable_id: String,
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
            /// A snapshot of who the participant is, such as `{ "name": "Ada" }`,
            /// from the resolver for their kind when they joined, or since the
            /// last [`refresh_meta`](crate::participants::refresh_meta). `None` with
            /// `CHAT_PARTICIPANT_META` off or no details.
            pub meta: Option<serde_json::Value>,
            /// When [`meta`](Self::meta) was last filled in, by joining,
            /// [`refresh_meta`](crate::participants::refresh_meta) or the
            /// [`RefreshParticipantMeta`](crate::participants::RefreshParticipantMeta) job.
            pub meta_refreshed_at: Option<Timestamp>,
            /// When the participant muted the conversation; see [`is_muted`](Self::is_muted).
            pub muted_at: Option<Timestamp>,
            /// When the mute ends. `None` with [`muted_at`](Self::muted_at) set
            /// means until they unmute.
            pub muted_until: Option<Timestamp>,
            /// When the participant pinned the conversation to the top of their inbox.
            pub pinned_at: Option<Timestamp>,
            /// The newest message an unread notification has told them about.
            pub notified_through_message_id: Option<i64>,
            /// When the member joined.
            pub created_at: Timestamp,
            /// When the row last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table!("participants", participant);

impl Participant {
    /// Who this member is.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id.as_str())
    }

    /// Whether the member is an admin of the conversation.
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin.as_str()
    }

    /// Whether the member has archived the conversation.
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }

    /// Whether the conversation is muted for this participant right now.
    /// A mute with an end time in the past no longer counts.
    pub fn is_muted(&self) -> bool {
        self.muted_at.is_some()
            && self
                .muted_until
                .is_none_or(|until| until > laravel::now().timestamp())
    }

    /// Whether the participant pinned the conversation to the top of their inbox.
    pub fn is_pinned(&self) -> bool {
        self.pinned_at.is_some()
    }

    /// Rows that belong to `who`, in any conversation.
    pub fn of(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Participant::messageable_type.eq(who.kind) & Participant::messageable_id.eq(who.id.as_str())
    }

    /// Rows that belong to any of `people`, in any conversation. With no
    /// people it matches nothing. The columns aren't tied to this table, so
    /// it fits any query over one table that stores participants.
    pub(crate) fn of_any<'a>(people: impl IntoIterator<Item = &'a ParticipantRef>) -> Condition {
        let mut by_kind: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for who in people {
            by_kind.entry(&who.kind).or_default().push(who.id.as_str());
        }

        laravel::db::any(by_kind.into_iter().map(|(kind, ids)| {
            laravel::db::col("messageable_type").eq(kind)
                & laravel::db::col("messageable_id").is_in(ids)
        }))
    }

    /// `who`'s membership as it is now, or [`ChatError::NotAParticipant`].
    /// Until the transaction this runs in ends, they can't be removed.
    /// Something a member does that takes a while (an upload, asking a
    /// resolver) checks this where it writes, since a check from before may
    /// no longer hold.
    pub(crate) async fn lock_member(
        conversation_id: i64,
        who: &ParticipantRef,
    ) -> laravel::Result<Participant> {
        let member = Participant::query()
            .filter(Participant::conversation_id.eq(conversation_id) & Participant::of(who))
            .lock_for_update()
            .first()
            .await?;

        member.ok_or_else(|| ChatError::NotAParticipant(who.key()).into())
    }

    /// Which of `people` are members of the conversation, in one query.
    pub(crate) async fn members_among(
        conversation_id: i64,
        people: &[ParticipantRef],
    ) -> laravel::Result<HashSet<ParticipantRef>> {
        if people.is_empty() {
            return Ok(HashSet::new());
        }

        Ok(Participant::query()
            .filter(Participant::conversation_id.eq(conversation_id) & Participant::of_any(people))
            .get()
            .await?
            .iter()
            .map(Participant::who)
            .collect())
    }

    /// The newest message the participant has read or cleared; 0 for none.
    /// Later messages from others are unread.
    pub(crate) fn seen_through(&self) -> i64 {
        self.last_read_message_id
            .unwrap_or(0)
            .max(self.cleared_through_message_id.unwrap_or(0))
    }

    /// Moves the read position forward to `message_id`. A position already
    /// past it stays, since another request may have moved it since this
    /// row was loaded. Returns whether it moved.
    pub(crate) async fn advance_read(&self, message_id: i64) -> laravel::Result<bool> {
        let moved = Participant::query()
            .filter(
                Participant::id.eq(self.id)
                    & (Participant::last_read_message_id.is_null()
                        | Participant::last_read_message_id.lt(message_id)),
            )
            .update_values(values! { last_read_message_id: message_id })
            .await?;

        Ok(moved > 0)
    }
}

impl crate::Conversation {
    /// Mutes the conversation for `who` until `until`, or until they unmute
    /// when `None`. A muted conversation still collects unread messages, but
    /// sends no unread notifications, except for messages that mention them.
    /// Muting again replaces the end time.
    pub async fn mute(
        &self,
        who: &impl Messageable,
        until: Option<Timestamp>,
    ) -> laravel::Result<Participant> {
        let mut participant = self.require_participation(who).await?;

        update!(participant {
            muted_at: laravel::now().timestamp(),
            muted_until: until,
        })
        .await?;

        Ok(participant)
    }

    /// Unmutes the conversation for `who`.
    pub async fn unmute(&self, who: &impl Messageable) -> laravel::Result<Participant> {
        let mut participant = self.require_participation(who).await?;

        if participant.muted_at.is_some() {
            update!(participant {
                muted_at: None::<Timestamp>,
                muted_until: None::<Timestamp>,
            })
            .await?;
        }

        Ok(participant)
    }

    /// Pins the conversation to the top of `who`'s inbox. Only they see it
    /// pinned. Pinning again keeps the first pin time.
    pub async fn pin_for(&self, who: &impl Messageable) -> laravel::Result<Participant> {
        let mut participant = self.require_participation(who).await?;

        if participant.pinned_at.is_none() {
            update!(participant {
                pinned_at: laravel::now().timestamp()
            })
            .await?;
        }

        Ok(participant)
    }

    /// Unpins the conversation from `who`'s inbox.
    pub async fn unpin_for(&self, who: &impl Messageable) -> laravel::Result<Participant> {
        let mut participant = self.require_participation(who).await?;

        if participant.pinned_at.is_some() {
            update!(participant {
                pinned_at: None::<Timestamp>
            })
            .await?;
        }

        Ok(participant)
    }
}
