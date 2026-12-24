use std::collections::HashMap;

use laravel::db;
use laravel::db::values;
use laravel::model::{create, model, row, update};
use laravel::time::Timestamp;

use crate::attachments::StoredFile;
use crate::broadcasting::{
    Turns, channel_version, dispatch, dispatch_in_turn, dispatch_move, dispatch_people,
};
use crate::events::{
    ConversationUpdated, MessageSent, MessagesRead, ParticipantRoleChanged, ParticipantsJoined,
    ParticipantsLeft, ParticipantsMentioned,
};
use crate::models::{Attachment, Mention, Message, Participant, ReplyPreview, SavedFrom};
use crate::tables::{self, Sql, with_table};
use crate::{
    ChatConfig, ChatError, ConversationCursor, MemberRemoval, Messageable, OutgoingMessage,
    ParticipantRef, Role,
};

macro_rules! conversation {
    ($($options:tt)*) => {
        /// A conversation: a direct one between exactly two participants, or a
        /// group whose members can change. Members are [`Participant`] rows.
        #[model($($options)*)]
        pub struct Conversation {
            /// Primary key.
            pub id: i64,
            /// Display name, usually set on groups.
            pub name: Option<String>,
            /// `false` for public conversations, which [`Conversation::public`] lists.
            #[default]
            pub private: bool,
            /// Set only on direct conversations; see [`Conversation::direct_key_for`].
            pub direct_key: Option<String>,
            /// Free-form JSON the application stores on the conversation.
            pub data: Option<serde_json::Value>,
            /// The newest message, for inbox previews.
            pub last_message_id: Option<i64>,
            /// When the newest message was sent. Inboxes sort by it.
            pub last_message_at: Option<Timestamp>,
            /// Part of the names of the conversation's channels, such as
            /// `chat.conversations.7.2` for version 2. It goes up when someone
            /// leaves or is removed, which puts what is broadcast from then on
            /// out of their reach, and when someone joins who may not see what
            /// was sent before; see [`broadcasting`](crate::broadcasting).
            #[default]
            pub channel_version: i64,
            /// When the conversation was started.
            pub created_at: Timestamp,
            /// When the conversation last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table!("conversations", conversation);

#[derive(Debug, db::FromRow)]
struct IdRow {
    id: i64,
}

/// Which messages to load: the newest `limit`, or the `limit` before a message.
#[derive(Clone, Copy, Debug)]
pub struct MessagePage {
    /// Load messages older than this message id. `None` loads the newest.
    pub before: Option<i64>,
    /// How many messages to load.
    pub limit: u64,
}

impl Default for MessagePage {
    fn default() -> Self {
        Self {
            before: None,
            limit: 25,
        }
    }
}

impl MessagePage {
    /// The newest `limit` messages.
    pub fn latest(limit: u64) -> Self {
        Self {
            before: None,
            limit,
        }
    }

    /// The `limit` messages just before `message_id`, for loading older
    /// history.
    pub fn before(message_id: i64, limit: u64) -> Self {
        Self {
            before: Some(message_id),
            limit,
        }
    }
}

/// Which public conversations to list: the most recently active `limit`, or
/// the `limit` after a place in the list.
#[derive(Clone, Copy, Debug)]
pub struct ConversationPage {
    /// List the conversations after this place: the
    /// [`cursor`](Conversation::cursor) of the last one of the page before.
    /// `None` starts at the top.
    pub before: Option<ConversationCursor>,
    /// How many conversations to list.
    pub limit: u64,
}

impl ConversationPage {
    /// The `limit` most recently active conversations.
    pub fn latest(limit: u64) -> Self {
        Self {
            before: None,
            limit,
        }
    }

    /// The `limit` conversations after `cursor`.
    pub fn before(cursor: ConversationCursor, limit: u64) -> Self {
        Self {
            before: Some(cursor),
            limit,
        }
    }
}

/// Which members to list: the `limit` who joined first, or the next `limit`
/// after one of them.
#[derive(Clone, Copy, Debug)]
pub struct ParticipantPage {
    /// List the members who joined after the one with this
    /// [`Participant::id`]. `None` starts with the first.
    pub after: Option<i64>,
    /// How many members to list.
    pub limit: u64,
}

impl ParticipantPage {
    /// The first `limit` members.
    pub fn first(limit: u64) -> Self {
        Self { after: None, limit }
    }

    /// The `limit` members after the one whose [`Participant::id`] is
    /// `participant_id`.
    pub fn after(participant_id: i64, limit: u64) -> Self {
        Self {
            after: Some(participant_id),
            limit,
        }
    }
}

/// New values for a conversation's name and data. Fields left `None` keep
/// their current value.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ConversationChanges {
    /// The new name, if it changes.
    pub name: Option<String>,
    /// The JSON that replaces the stored data, if it changes.
    pub data: Option<serde_json::Value>,
}

impl ConversationChanges {
    /// No changes yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Renames the conversation.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Replaces the conversation's data.
    pub fn data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }
}

/// How many rows one insert or delete statement covers at most, to stay
/// under the databases' limits on bound values.
const INSERT_CHUNK: usize = 1_000;

/// The most characters a conversation's name or a message's type can have,
/// which is what their columns hold.
pub(crate) const MAX_NAME_CHARS: usize = 255;

/// A conversation's name as it can be stored, or an error when it is longer
/// than its column.
pub(crate) fn clean_name(name: Option<String>) -> Result<Option<String>, ChatError> {
    let name = name.map(crate::text::without_nul);

    if name
        .as_ref()
        .is_some_and(|name| name.chars().count() > MAX_NAME_CHARS)
    {
        return Err(ChatError::NameTooLong);
    }

    Ok(name)
}

impl Conversation {
    /// The [`channel_version`](Self::channel_version) as it is now. `None`
    /// when there is no such conversation. Never from a read replica, which
    /// may not know yet that someone was removed.
    pub(crate) async fn current_channel_version(id: i64) -> laravel::Result<Option<i64>> {
        Ok(Conversation::query()
            .filter(Conversation::id.eq(id))
            .use_write_connection()
            .pluck(Conversation::channel_version)
            .await?
            .first()
            .copied())
    }

    /// The conversation as it is now. Until the transaction this runs in
    /// ends, nobody can send to it, join it or be removed.
    async fn lock(&self) -> laravel::Result<Conversation> {
        Conversation::query()
            .filter(Conversation::id.eq(self.id))
            .lock_for_update()
            .first_or_fail()
            .await
    }

    /// Moves live updates to new channels, which everyone has to ask to join
    /// again. Call it on a [locked](Self::lock) conversation, in the
    /// transaction that changes who is a member.
    pub(crate) async fn move_channels(&mut self) -> laravel::Result<()> {
        let next = self.channel_version + 1;
        update!(self {
            channel_version: next
        })
        .await?;

        Ok(())
    }

    /// Whether this is a direct conversation, between two participants or
    /// one participant and themselves.
    pub fn is_direct(&self) -> bool {
        self.direct_key.is_some()
    }

    /// The key that identifies the direct conversation between two
    /// participants, the same whichever order they are given in, such as
    /// `user:1|user:2`. A pair whose key would be longer than the column's
    /// 255 characters is stored as `sha256:` and the key's hash instead.
    pub fn direct_key_for(a: &ParticipantRef, b: &ParticipantRef) -> String {
        let (first, second) = if a <= b { (a, b) } else { (b, a) };
        let key = format!("{}|{}", first.key(), second.key());

        if key.chars().count() <= 255 {
            return key;
        }

        format!("sha256:{}", crate::text::sha256_hex(key.as_bytes()))
    }

    /// The direct conversation between two participants, if there is one.
    /// Give the same participant twice for their conversation with themselves.
    /// One indexed lookup, rather than intersecting both members' conversations.
    pub async fn between(
        a: &impl Messageable,
        b: &impl Messageable,
    ) -> laravel::Result<Option<Conversation>> {
        let key = Self::direct_key_for(&a.participant_ref(), &b.participant_ref());

        Conversation::first_where(Conversation::direct_key.eq(key)).await
    }

    /// The place in the list of public conversations just after this one,
    /// for [`ConversationPage::before`].
    pub fn cursor(&self) -> ConversationCursor {
        ConversationCursor {
            pinned: false,
            last_message_at: self.last_message_at,
            id: self.id,
        }
    }

    /// Everyone in the conversation, in the order they joined. In a group
    /// that can grow large, use
    /// [`participants_page`](Self::participants_page).
    pub async fn participants(&self) -> laravel::Result<Vec<Participant>> {
        Participant::query()
            .filter(Participant::conversation_id.eq(self.id))
            .order_by(Participant::id)
            .get()
            .await
    }

    /// The members in the order they joined, a page at a time.
    pub async fn participants_page(
        &self,
        page: ParticipantPage,
    ) -> laravel::Result<Vec<Participant>> {
        Participant::query()
            .filter(
                Participant::conversation_id.eq(self.id)
                    & Participant::id.gt(page.after.unwrap_or(0)),
            )
            .order_by(Participant::id)
            .limit(page.limit)
            .get()
            .await
    }

    /// How many members the conversation has.
    pub async fn participant_count(&self) -> laravel::Result<u64> {
        Participant::query()
            .filter(Participant::conversation_id.eq(self.id))
            .count()
            .await
    }

    /// `who`'s membership of this conversation, if they are in it.
    pub async fn participation(
        &self,
        who: &impl Messageable,
    ) -> laravel::Result<Option<Participant>> {
        Participant::query()
            .filter(Participant::conversation_id.eq(self.id) & Participant::of(who))
            .first()
            .await
    }

    pub(crate) async fn require_participation(
        &self,
        who: &impl Messageable,
    ) -> laravel::Result<Participant> {
        match self.participation(who).await? {
            Some(participant) => Ok(participant),
            None => Err(ChatError::NotAParticipant(who.participant_ref().key()).into()),
        }
    }

    /// Whether `who` is a member of this conversation.
    pub async fn has_participant(&self, who: &impl Messageable) -> laravel::Result<bool> {
        Participant::query()
            .filter(Participant::conversation_id.eq(self.id) & Participant::of(who))
            .exists()
            .await
    }

    /// Adds participants on behalf of `actor`, who must be a member. With
    /// [`MemberRemoval::Admins`], only admins may add people, so a removed
    /// member can't simply be added back. [`add_participants`](Self::add_participants)
    /// skips these checks for the app's own trusted code.
    pub async fn add_participants_as(
        &self,
        actor: &impl Messageable,
        people: &[ParticipantRef],
        rule: MemberRemoval,
    ) -> laravel::Result<()> {
        let actor = self.require_participation(actor).await?;
        Self::ensure_can_add(&actor, rule)?;

        self.add(people, Some((&actor.who(), rule))).await
    }

    fn ensure_can_add(actor: &Participant, rule: MemberRemoval) -> Result<(), ChatError> {
        if rule == MemberRemoval::Admins && !actor.is_admin() {
            return Err(ChatError::NotAllowedToAdd);
        }

        Ok(())
    }

    /// Adds participants to a group conversation. Anyone already in it is skipped.
    pub async fn add_participants(&self, people: &[ParticipantRef]) -> laravel::Result<()> {
        self.add(people, None).await
    }

    /// Adds `people`, on behalf of a member when `actor` names one.
    async fn add(
        &self,
        people: &[ParticipantRef],
        actor: Option<(&ParticipantRef, MemberRemoval)>,
    ) -> laravel::Result<()> {
        if self.is_direct() {
            return Err(ChatError::DirectConversationIsFixed.into());
        }

        let found = crate::participants::check(people).await?;
        let (added, before, version) = tables::transaction(async |_| {
            // Read now, not from this copy, which may be older than the
            // newest message. The lock makes sends wait until the new
            // members are in.
            let mut current = self.lock().await?;

            // Asking the resolvers can take a while. Someone removed in the
            // meantime must not add anyone, themselves least of all.
            if let Some((actor, rule)) = actor {
                let actor = Participant::lock_member(self.id, actor).await?;
                Self::ensure_can_add(&actor, rule)?;
            }

            let added = current.insert_participants(people, &found).await?;

            let before = current.channel_version;
            let hides_history = !laravel::config()
                .section::<ChatConfig>()
                .new_members_see_history;
            if hides_history && !added.is_empty() {
                current.move_channels().await?;
            }

            Ok((added, before, current.channel_version))
        })
        .await?;

        if !added.is_empty() {
            dispatch_move(&added, |participants| ParticipantsJoined {
                conversation_id: self.id,
                participants,
                channel_version: version,
                previous_channel_version: before,
            })
            .await?;
        }

        Ok(())
    }

    /// Inserts the given participants that are not already members, and
    /// returns the ones it inserted. New members start with everything
    /// sent so far marked as read and, unless `CHAT_NEW_MEMBERS_SEE_HISTORY`
    /// is on, hidden from them. That goes by `last_message_id`, so call this
    /// on a conversation that was just created or locked.
    /// `found` is what [`participants::check`](crate::participants::check)
    /// returned for them, kept as each new member's `meta`.
    pub(crate) async fn insert_participants(
        &self,
        people: &[ParticipantRef],
        found: &crate::DetailsMap,
    ) -> laravel::Result<Vec<ParticipantRef>> {
        let keep_meta = crate::participants::keeps_meta();
        let now = laravel::now().timestamp();
        let see_history = laravel::config()
            .section::<ChatConfig>()
            .new_members_see_history;
        let cleared_through = if see_history {
            None
        } else {
            self.last_message_id
        };

        let mut seen = Participant::members_among(self.id, people).await?;
        let added: Vec<ParticipantRef> = people
            .iter()
            .filter(|who| seen.insert((*who).clone()))
            .cloned()
            .collect();

        for chunk in added.chunks(INSERT_CHUNK) {
            Participant::insert(chunk.iter().map(|who| {
                let snapshot = keep_meta.then(|| found.get(who).cloned()).flatten();
                row!(Participant {
                    conversation_id: self.id,
                    messageable_type: who.kind.as_str(),
                    messageable_id: who.id.to_string(),
                    last_read_message_id: self.last_message_id,
                    cleared_through_message_id: cleared_through,
                    meta_refreshed_at: snapshot.as_ref().map(|_| now),
                    meta: snapshot,
                })
            }))
            .await?;
        }

        Ok(added)
    }

    /// Removes participants from a group conversation. Their messages stay,
    /// still attributed to them.
    ///
    /// Live updates stop reaching them too, whatever their client does: the
    /// conversation's [`channel_version`](Self::channel_version) goes up, and
    /// everything from then on is broadcast on channels they can't join. The
    /// members who stay have to follow, as [`ParticipantsLeft`] tells them.
    pub async fn remove_participants(&self, people: &[ParticipantRef]) -> laravel::Result<()> {
        self.remove(people, None).await
    }

    /// Removes `people`, on behalf of a member when `actor` names one.
    async fn remove(
        &self,
        people: &[ParticipantRef],
        actor: Option<(&ParticipantRef, MemberRemoval)>,
    ) -> laravel::Result<()> {
        let (removed, before, version) = tables::transaction(async |_| {
            // Messages being sent wait for this, or this for them, so each
            // one is either from before the removal or refused.
            let mut current = self.lock().await?;

            if let Some((actor, rule)) = actor {
                let member = Participant::lock_member(self.id, actor).await?;
                let allowed = match rule {
                    MemberRemoval::LeaveOnly => false,
                    MemberRemoval::Admins => member.is_admin(),
                    MemberRemoval::AnyMember => true,
                };
                if !allowed && people.iter().any(|who| who != actor) {
                    return Err(ChatError::NotAllowedToRemove.into());
                }
            }
            if self.is_direct() {
                return Err(ChatError::DirectConversationIsFixed.into());
            }

            let before = current.channel_version;

            let mut members = Participant::members_among(self.id, people).await?;
            let removed: Vec<ParticipantRef> = people
                .iter()
                .filter(|who| members.remove(*who))
                .cloned()
                .collect();

            for chunk in removed.chunks(INSERT_CHUNK) {
                Participant::query()
                    .filter(Participant::conversation_id.eq(self.id) & Participant::of_any(chunk))
                    .delete()
                    .await?;
            }

            if !removed.is_empty() {
                current.move_channels().await?;
            }

            Ok((removed, before, current.channel_version))
        })
        .await?;

        if !removed.is_empty() {
            dispatch_move(&removed, |participants| ParticipantsLeft {
                conversation_id: self.id,
                participants,
                channel_version: version,
                previous_channel_version: before,
            })
            .await?;
        }

        Ok(())
    }

    /// Removes `target` on behalf of `actor`, following the app's removal
    /// rule. Removing yourself (leaving) is always allowed.
    /// [`remove_participants`](Self::remove_participants) skips these checks
    /// for the app's own trusted code.
    pub async fn remove_participant_as(
        &self,
        actor: &impl Messageable,
        target: &impl Messageable,
        rule: MemberRemoval,
    ) -> laravel::Result<()> {
        let actor = actor.participant_ref();

        self.remove(&[target.participant_ref()], Some((&actor, rule)))
            .await
    }

    /// Renames the conversation or replaces its data on behalf of `actor`.
    /// In a group, only admins may do this; in a direct conversation, either
    /// participant may. [`update_details`](Self::update_details) skips the
    /// check for the app's own trusted code.
    pub async fn update_details_as(
        &mut self,
        actor: &impl Messageable,
        changes: ConversationChanges,
    ) -> laravel::Result<()> {
        self.change_details(changes, Some(&actor.participant_ref()))
            .await
    }

    /// Renames the conversation or replaces its data without checking who
    /// asks. `data` larger than `CHAT_MAX_DATA_BYTES` is refused, and so is a
    /// name of more than 255 characters.
    pub async fn update_details(&mut self, changes: ConversationChanges) -> laravel::Result<()> {
        self.change_details(changes, None).await
    }

    /// Makes `changes`, on behalf of a member when `actor` names one.
    async fn change_details(
        &mut self,
        changes: ConversationChanges,
        actor: Option<&ParticipantRef>,
    ) -> laravel::Result<()> {
        let changed = tables::transaction(async |_| {
            let mut current = self.lock().await?;

            if let Some(actor) = actor {
                let member = Participant::lock_member(self.id, actor).await?;
                if !self.is_direct() && !member.is_admin() {
                    return Err(ChatError::NotAllowedToEditConversation.into());
                }
            }

            laravel::config()
                .section::<ChatConfig>()
                .check_data_size(changes.data.as_ref())?;
            let name = clean_name(changes.name)?;

            if name.is_none() && changes.data.is_none() {
                return Ok(false);
            }
            if let Some(name) = name {
                update!(current { name }).await?;
            }
            if let Some(data) = changes.data {
                update!(current { data }).await?;
            }
            *self = current;

            Ok(true)
        })
        .await?;

        if !changed {
            return Ok(());
        }

        dispatch(ConversationUpdated {
            conversation_id: self.id,
            name: self.name.clone(),
            data: self.data.clone(),
            channel_version: channel_version(self.id).await?,
        })
        .await?;

        Ok(())
    }

    /// Changes `target`'s role. Only admins of the conversation may do this.
    pub async fn set_role_as(
        &self,
        actor: &impl Messageable,
        target: &impl Messageable,
        role: Role,
    ) -> laravel::Result<Participant> {
        self.change_role(target, role, Some(&actor.participant_ref()))
            .await
    }

    /// Changes `target`'s role without checking who asks.
    pub async fn set_role_unchecked(
        &self,
        target: &impl Messageable,
        role: Role,
    ) -> laravel::Result<Participant> {
        self.change_role(target, role, None).await
    }

    /// Changes `target`'s role, on behalf of a member when `actor` names one.
    async fn change_role(
        &self,
        target: &impl Messageable,
        role: Role,
        actor: Option<&ParticipantRef>,
    ) -> laravel::Result<Participant> {
        let (before, participant) = tables::transaction(async |_| {
            // Two admins who demote each other at once don't both succeed.
            self.lock().await?;

            if let Some(actor) = actor
                && !Participant::lock_member(self.id, actor).await?.is_admin()
            {
                return Err(ChatError::NotAnAdmin.into());
            }
            if self.is_direct() {
                return Err(ChatError::DirectConversationIsFixed.into());
            }

            let before = Participant::lock_member(self.id, &target.participant_ref())
                .await?
                .role;

            Ok((before, self.write_role(target, role).await?))
        })
        .await?;

        if before != participant.role {
            dispatch(ParticipantRoleChanged {
                conversation_id: self.id,
                participant: participant.who(),
                role: participant.role.clone(),
                channel_version: channel_version(self.id).await?,
            })
            .await?;
        }

        Ok(participant)
    }

    /// Stores `target`'s role without an event, for a conversation that is
    /// still being set up.
    pub(crate) async fn write_role(
        &self,
        target: &impl Messageable,
        role: Role,
    ) -> laravel::Result<Participant> {
        let mut participant = self.require_participation(target).await?;
        update!(participant {
            role: role.as_str()
        })
        .await?;

        Ok(participant)
    }

    /// Tells the others in the conversation that `who`, a member, started
    /// (`typing: true`) or stopped typing, with [`ParticipantTyping`]. It is
    /// published at once and nothing is stored. A failed publish is
    /// reported rather than returned, since an indicator is only a hint.
    ///
    /// [`ParticipantTyping`]: crate::events::ParticipantTyping
    pub async fn typing(&self, who: &impl Messageable, typing: bool) -> laravel::Result<()> {
        self.require_participation(who).await?;

        let event = crate::events::ParticipantTyping {
            conversation_id: self.id,
            participant: who.participant_ref(),
            typing,
            channel_version: channel_version(self.id).await?,
        };

        if let Err(error) = laravel::broadcast::event(event).to_others().await {
            laravel::report(error);
        }

        Ok(())
    }

    /// Sends a message from `from`, who must be a participant.
    ///
    /// This writes one message row, whatever the size of the conversation,
    /// plus a row per attachment. Attachments are written to storage first;
    /// if saving the message then fails, they are deleted again. A reply
    /// must be to a message in this conversation that `from` can see and
    /// that wasn't unsent. The sender's own read position moves past their
    /// message.
    ///
    /// If `from` is removed while the attachments are written, the message is
    /// refused with [`ChatError::NotAParticipant`]. If they were also added
    /// back, it is sent, but a reply to a message that this hid from them is
    /// refused with [`ChatError::InvalidReplyTarget`].
    pub async fn send(
        &mut self,
        from: &impl Messageable,
        message: impl Into<OutgoingMessage>,
    ) -> laravel::Result<Message> {
        self.send_answer(from, message.into(), None).await
    }

    /// [`send`](Self::send), refused when `from` can no longer see the
    /// message it `answers`, which it need not be a reply to.
    pub(crate) async fn send_answer(
        &mut self,
        from: &impl Messageable,
        mut message: OutgoingMessage,
        answers: Option<i64>,
    ) -> laravel::Result<Message> {
        message.body = crate::text::without_nul(message.body);
        message.kind = crate::text::without_nul(message.kind);

        if message.body.trim().is_empty() && message.attachments.is_empty() {
            return Err(ChatError::EmptyMessage.into());
        }

        let config = laravel::config().section::<ChatConfig>().clone();
        config.check_data_size(message.data.as_ref())?;
        if message.kind.chars().count() > MAX_NAME_CHARS {
            return Err(ChatError::MessageTypeTooLong.into());
        }
        crate::attachments::check(&message.attachments)?;

        let sender = from.participant_ref();
        let participant = self.require_participation(&sender).await?;

        if let Some(parent_id) = message.reply_to_id {
            self.ensure_can_reply_to(&participant, parent_id).await?;
        }

        let files = crate::attachments::store_all(self.id, &message.attachments).await?;

        self.deliver(sender, message, files, None, answers).await
    }

    /// Saves a message that has been checked, from `sender`, and dispatches
    /// its events. `files` are its attachments, already on their disk; they
    /// are deleted again if saving fails. `sender` must still be a member,
    /// and still see the message it replies to and the one it `answers`.
    pub(crate) async fn deliver(
        &mut self,
        sender: ParticipantRef,
        message: OutgoingMessage,
        files: Vec<StoredFile>,
        saved_from: Option<SavedFrom>,
        answers: Option<i64>,
    ) -> laravel::Result<Message> {
        let encrypt = laravel::config().section::<ChatConfig>().encrypt_messages;
        let turns = laravel::resolve::<Turns>().await?;

        let saved = tables::transaction(async |_| {
            let stored_body = if encrypt {
                laravel::crypt::encrypt_string(&message.body)?
            } else {
                message.body.clone()
            };

            // One send at a time per conversation, from before the message
            // gets its id until it commits. Otherwise a message could commit
            // after one with a higher id, which leaves `last_message_id` on
            // the older one, and lets a reader's position pass a message
            // they were never shown as unread.
            let channel_version = self.lock().await?.channel_version;

            // Storing the attachments can take a while, and the sender may
            // have been removed since they were checked, or also added back,
            // with less to see.
            let participant = Participant::lock_member(self.id, &sender).await?;
            if let Some(parent_id) = message.reply_to_id {
                self.ensure_can_reply_to(&participant, parent_id).await?;
            }
            if let Some(id) = answers {
                let answered = Message::find(id).await?;
                let sees = match &answered {
                    Some(answered) => Self::can_see(&participant, answered).await?,
                    None => false,
                };
                if !sees {
                    return Err(ChatError::InvalidReplyTarget.into());
                }
            }

            let sent = create!(Message {
                conversation_id: self.id,
                sender_type: sender.kind.as_str(),
                sender_id: sender.id.to_string(),
                kind: message.kind.as_str(),
                body: stored_body.as_str(),
                is_encrypted: encrypt,
                data: message.data.clone(),
                reply_to_id: message.reply_to_id,
                saved_from: saved_from.clone(),
            })
            .await?;
            // After the insert: on SQLite only a write takes the lock.
            let turn = turns.take(self.id);

            let mut attachments = Vec::with_capacity(files.len());
            for file in &files {
                attachments.push(
                    create!(Attachment {
                        message_id: sent.id,
                        disk: file.disk.as_str(),
                        path: file.path.as_str(),
                        name: file.name.as_str(),
                        mime_type: file.mime_type.clone(),
                        size: file.size,
                        is_image: file.is_image,
                    })
                    .await?,
                );
            }

            update!(self {
                last_message_id: sent.id,
                last_message_at: sent.created_at,
            })
            .await?;

            participant.advance_read(sent.id).await?;

            let mentioned = Mention::store(&sent, &message.mentions).await?;

            Ok((sent, attachments, mentioned, turn, channel_version))
        })
        .await;

        let (mut sent, attachments, mentioned, mut turn, channel_version) = match saved {
            Ok(saved) => saved,
            Err(error) => {
                crate::attachments::remove(&files).await;
                return Err(error);
            }
        };

        // Hand back the plain text, as every read path does.
        sent.body = message.body;

        let event = MessageSent {
            conversation_id: self.id,
            message_id: sent.id,
            sender: sender.clone(),
            message: sent.clone(),
            attachments,
            channel_version,
        };
        turn.wait().await;
        event.publish_now().await;
        dispatch_in_turn(event, Some(turn)).await?;

        if !mentioned.is_empty() {
            dispatch_people(&mentioned, |participants| ParticipantsMentioned {
                conversation_id: self.id,
                message_id: sent.id,
                by: sender.clone(),
                participants,
            })
            .await?;
        }

        Ok(sent)
    }

    /// Checks that `participant` may reply to `parent_id`: it is in this
    /// conversation, they can see it, and it wasn't unsent.
    async fn ensure_can_reply_to(
        &self,
        participant: &Participant,
        parent_id: i64,
    ) -> laravel::Result<()> {
        let parent = Message::query()
            .filter(Message::id.eq(parent_id) & Message::conversation_id.eq(self.id))
            .first()
            .await?;

        let Some(parent) = parent else {
            return Err(ChatError::InvalidReplyTarget.into());
        };

        if !Self::can_see(participant, &parent).await? {
            return Err(ChatError::InvalidReplyTarget.into());
        }

        if parent.is_unsent() {
            return Err(ChatError::MessageUnsent.into());
        }

        Ok(())
    }

    /// Whether `participant` can see `message`: it isn't from before they
    /// cleared the conversation (or joined, when new members don't see
    /// history), and they didn't delete it for themselves.
    pub(crate) async fn can_see(
        participant: &Participant,
        message: &Message,
    ) -> laravel::Result<bool> {
        if message.id <= participant.cleared_through_message_id.unwrap_or(0) {
            return Ok(false);
        }

        Ok(!message.is_deleted_for(&participant.who()).await?)
    }

    /// A message of this conversation that `who` can see, with its body as
    /// plain text. Others, and messages that don't exist, are `None`.
    pub async fn visible_message(
        &self,
        who: &impl Messageable,
        message_id: i64,
    ) -> laravel::Result<Option<Message>> {
        let participant = self.require_participation(who).await?;
        let message = Message::query()
            .filter(Message::id.eq(message_id) & Message::conversation_id.eq(self.id))
            .first()
            .await?;

        match message {
            Some(mut message) if Self::can_see(&participant, &message).await? => {
                message.decrypt()?;
                Ok(Some(message))
            }
            _ => Ok(None),
        }
    }

    /// The replies to `message_id` that `who` can see, newest first, paged
    /// like [`messages_for`](Self::messages_for).
    pub async fn replies_for(
        &self,
        who: &impl Messageable,
        message_id: i64,
        page: MessagePage,
    ) -> laravel::Result<Vec<Message>> {
        let participant = self.require_participation(who).await?;

        let mut condition = Message::conversation_id.eq(self.id)
            & Message::reply_to_id.eq(message_id)
            & Message::id.gt(participant.cleared_through_message_id.unwrap_or(0))
            & Message::id.is_not_in(Message::deleted_ids_for(&participant.who()));

        if let Some(before) = page.before {
            condition &= Message::id.lt(before);
        }

        let mut messages = Message::query()
            .filter(condition)
            .order_by(Message::id.desc())
            .limit(page.limit)
            .get()
            .await?;

        Message::decrypt_all(&mut messages)?;

        Ok(messages)
    }

    /// Previews of the messages that `replies` answer, keyed by the answered
    /// message's id, in a few queries for the whole page. A message `who`
    /// can't see, such as one from before they joined, gets no preview, so
    /// a reply doesn't leak hidden history.
    pub async fn reply_previews(
        &self,
        who: &impl Messageable,
        replies: &[Message],
    ) -> laravel::Result<HashMap<i64, ReplyPreview>> {
        let mut parent_ids: Vec<i64> = replies.iter().filter_map(|m| m.reply_to_id).collect();
        parent_ids.sort_unstable();
        parent_ids.dedup();

        if parent_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let participant = self.require_participation(who).await?;
        let mut parents = Message::query()
            .filter(
                Message::conversation_id.eq(self.id)
                    & Message::id.is_in(parent_ids)
                    & Message::id.gt(participant.cleared_through_message_id.unwrap_or(0))
                    & Message::id.is_not_in(Message::deleted_ids_for(&participant.who())),
            )
            .get()
            .await?;
        Message::decrypt_all(&mut parents)?;

        let ids: Vec<i64> = parents.iter().map(|m| m.id).collect();
        let attachments = Attachment::for_messages(&ids).await?;

        Ok(parents
            .iter()
            .map(|parent| {
                let count = attachments.get(&parent.id).map_or(0, Vec::len) as u64;
                (parent.id, ReplyPreview::of(parent, count))
            })
            .collect())
    }

    /// The messages `who` can see, newest first. Messages from before they
    /// cleared the conversation, and messages they deleted for themselves,
    /// are left out. Unsent messages stay, with an empty body and
    /// [`unsent_at`](Message::unsent_at) set, so clients can show a placeholder.
    pub async fn messages_for(
        &self,
        who: &impl Messageable,
        page: MessagePage,
    ) -> laravel::Result<Vec<Message>> {
        let participant = self.require_participation(who).await?;

        self.messages_as(&participant, page).await
    }

    /// [`messages_for`](Self::messages_for) with the membership already loaded.
    pub(crate) async fn messages_as(
        &self,
        participant: &Participant,
        page: MessagePage,
    ) -> laravel::Result<Vec<Message>> {
        let me = participant.who();
        let (kind, id) = (me.kind.as_str(), me.id.as_str());
        let cleared = participant.cleared_through_message_id.unwrap_or(0);
        let before = page.before.unwrap_or(i64::MAX);
        let limit = i64::try_from(page.limit).unwrap_or(i64::MAX);

        // The limit is a bound value on purpose, here and in `unread_ids`.
        // The query builder writes it into the SQL, and PostgreSQL then plans
        // the prepared statement for a conversation of average size: read all
        // of it, sort, keep a page. In a very large one that takes most of a
        // second. With a limit it can't see, it walks the index instead.
        let mut messages = Sql::new(
            "SELECT m.* FROM chat_messages m
             WHERE m.conversation_id = {conversation}
               AND m.id > {cleared}
               AND m.id < {before}
               AND m.id NOT IN (
                 SELECT d.message_id FROM chat_message_deletions d
                 WHERE d.messageable_type = {kind} AND d.messageable_id = {id})
             ORDER BY m.id DESC
             LIMIT {limit}",
        )
        .bind("conversation", self.id)
        .bind("cleared", cleared)
        .bind("before", before)
        .bind("kind", kind)
        .bind("id", id)
        .bind("limit", limit)
        .query()?
        .select_as::<Message>()
        .await?;

        Message::decrypt_all(&mut messages)?;

        Ok(messages)
    }

    /// How many messages from others `who` has not read yet, leaving out
    /// any they deleted for themselves and any that were unsent. Counting
    /// stops at [`MAX_UNREAD_COUNT`](crate::MAX_UNREAD_COUNT), which means
    /// "that many or more".
    pub async fn unread_count(&self, who: &impl Messageable) -> laravel::Result<u64> {
        let participant = self.require_participation(who).await?;

        self.unread_count_as(&participant).await
    }

    /// [`unread_count`](Self::unread_count) with the membership already loaded.
    pub(crate) async fn unread_count_as(&self, participant: &Participant) -> laravel::Result<u64> {
        Ok(self.unread_ids(participant).await?.len() as u64)
    }

    /// The newest messages from others the participant hasn't read, newest
    /// first, at most [`MAX_UNREAD_COUNT`](crate::MAX_UNREAD_COUNT) of them.
    pub(crate) async fn unread_ids(&self, participant: &Participant) -> laravel::Result<Vec<i64>> {
        let me = participant.who();
        let (kind, id) = (me.kind.as_str(), me.id.as_str());
        let seen = participant.seen_through();
        let limit = crate::MAX_UNREAD_COUNT as i64;

        // See `messages_as` for why the limit is a bound value.
        let rows = Sql::new(
            "SELECT m.id AS id FROM chat_messages m
             WHERE m.conversation_id = {conversation}
               AND m.id > {seen}
               AND m.unsent_at IS NULL
               AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
               AND m.id NOT IN (
                 SELECT d.message_id FROM chat_message_deletions d
                 WHERE d.messageable_type = {kind} AND d.messageable_id = {id})
             ORDER BY m.id DESC
             LIMIT {limit}",
        )
        .bind("conversation", self.id)
        .bind("seen", seen)
        .bind("kind", kind)
        .bind("id", id)
        .bind("limit", limit)
        .query()?
        .select_as::<IdRow>()
        .await?;

        Ok(rows.into_iter().map(|row| row.id).collect())
    }

    /// Marks everything in the conversation as read for `who`, and sends a
    /// [`MessagesRead`] receipt when their read position moved.
    pub async fn mark_read(&self, who: &impl Messageable) -> laravel::Result<()> {
        let participant = self.require_participation(who).await?;

        self.mark_read_as(&participant).await
    }

    pub(crate) async fn mark_read_as(&self, participant: &Participant) -> laravel::Result<()> {
        if let Some(last) = self.last_message_id
            && participant
                .last_read_message_id
                .is_none_or(|read| read < last)
            && participant.advance_read(last).await?
        {
            dispatch(MessagesRead {
                conversation_id: self.id,
                by: participant.who(),
                last_read_message_id: last,
                channel_version: channel_version(self.id).await?,
            })
            .await?;
        }

        Ok(())
    }

    /// Hides the conversation's history so far from `who`, and marks it read.
    /// Other participants still see every message.
    pub async fn clear(&self, who: &impl Messageable) -> laravel::Result<()> {
        let participant = self.require_participation(who).await?;

        if let Some(last) = self.last_message_id {
            participant.advance_read(last).await?;
            Participant::query()
                .filter(
                    Participant::id.eq(participant.id)
                        & (Participant::cleared_through_message_id.is_null()
                            | Participant::cleared_through_message_id.lt(last)),
                )
                .update_values(values! { cleared_through_message_id: last })
                .await?;
        }

        Ok(())
    }

    /// Moves the conversation out of `who`'s inbox, until they unarchive it.
    pub async fn archive(&self, who: &impl Messageable) -> laravel::Result<()> {
        let mut participant = self.require_participation(who).await?;

        if participant.archived_at.is_none() {
            update!(participant {
                archived_at: laravel::now()
            })
            .await?;
        }

        Ok(())
    }

    /// Puts the conversation back in `who`'s inbox.
    pub async fn unarchive(&self, who: &impl Messageable) -> laravel::Result<()> {
        let mut participant = self.require_participation(who).await?;

        if participant.archived_at.is_some() {
            update!(participant {
                archived_at: None::<Timestamp>
            })
            .await?;
        }

        Ok(())
    }
}
