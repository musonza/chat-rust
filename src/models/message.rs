use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::{create, model, update};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::broadcasting::{channel_version, dispatch};
use crate::events::{
    MessageDeletedForParticipant, MessageEdited, MessageFlagged, MessageReactionAdded,
    MessageReactionRemoved, MessageRemoved, MessageRestoredForParticipant, MessageUnflagged,
    MessageUnsent,
};
use crate::models::{
    Attachment, Mention, MessageDeletion, MessageFlag, MessagePin, Participant, Reaction,
};
use crate::tables::{self, Sql, prefixed, with_table};
use crate::text::without_nul;
use crate::{
    ChatConfig, ChatError, Conversation, FlaggedCursor, Messageable, OutgoingMessage,
    ParticipantRef,
};

macro_rules! message {
    ($($options:tt)*) => {
        /// A message in a conversation. Load messages through [`Conversation`]
        /// methods such as [`Conversation::messages_for`], which leave out what the
        /// reader deleted or cleared and decrypt bodies.
        ///
        /// [`Conversation`]: crate::Conversation
        /// [`Conversation::messages_for`]: crate::Conversation::messages_for
        #[model($($options)*)]
        pub struct Message {
            /// Primary key. Ids grow with time, so they double as the paging cursor
            /// and the read watermark.
            pub id: i64,
            /// The conversation the message belongs to.
            pub conversation_id: i64,
            /// The sender's model type; see [`Message::sender`].
            pub sender_type: String,
            /// The sender's key; see [`Message::sender`].
            pub sender_id: String,
            /// The message type, such as `text` or `image`.
            #[column("type")]
            #[serde(rename = "type")]
            #[default]
            pub kind: String,
            /// The message text. Messages from this crate's APIs always carry plain
            /// text here, even when [`is_encrypted`](Self::is_encrypted) is set; a
            /// message loaded with your own query needs [`decrypt`](Self::decrypt).
            pub body: String,
            /// Whether the database stores `body` encrypted (`CHAT_ENCRYPT_MESSAGES`).
            #[default]
            pub is_encrypted: bool,
            /// Free-form JSON sent with the message, such as an image URL.
            pub data: Option<serde_json::Value>,
            /// The message this one replies to, if any. It stays set when that
            /// message is unsent.
            #[default]
            pub reply_to_id: Option<i64>,
            /// Where the message was copied from, when it was made by
            /// [`save_to_notes`](Self::save_to_notes).
            #[default]
            pub saved_from: Option<SavedFrom>,
            /// When the sender last edited the message, if ever.
            #[default]
            pub edited_at: Option<Timestamp>,
            /// When the sender unsent the message for everyone. An unsent message
            /// stays in the timeline with an empty `body` and no `data`, so clients
            /// can show "message unsent" in its place.
            #[default]
            pub unsent_at: Option<Timestamp>,
            /// When a moderator removed the message with [`remove`](Self::remove).
            /// A removed message is also unsent, so it is emptied and left out the
            /// same way; this tells clients to say "removed by a moderator" instead.
            #[default]
            pub removed_at: Option<Timestamp>,
            /// When the message was sent.
            pub created_at: Timestamp,
            /// When the row last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table!("messages", message);

/// Where a message in someone's notes was copied from; see
/// [`Message::save_to_notes`]. The original may have been edited or unsent
/// since, and the person may have left its conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
#[non_exhaustive]
pub struct SavedFrom {
    /// The conversation the original is in.
    pub conversation_id: i64,
    /// The original message's id.
    pub message_id: i64,
    /// The kind of participant who sent the original, such as `user`.
    pub sender_type: String,
    /// The id of the participant who sent the original.
    pub sender_id: String,
    /// When the original was sent.
    pub sent_at: Timestamp,
}

impl SavedFrom {
    /// Who sent the original.
    pub fn sender(&self) -> ParticipantRef {
        ParticipantRef::new(self.sender_type.clone(), self.sender_id.as_str())
    }
}

/// A message with how many people flagged it, for a moderation queue.
#[derive(Clone, Debug, Serialize)]
pub struct FlaggedMessage {
    /// The flagged message. Its fields are flattened into the JSON form.
    #[serde(flatten)]
    pub message: Message,
    /// How many participants flagged it.
    pub flag_count: i64,
    #[serde(skip)]
    last_flag_id: i64,
}

impl FlaggedMessage {
    /// The place in the moderation queue just after this message, for
    /// [`FlaggedPage::before`].
    pub fn cursor(&self) -> FlaggedCursor {
        FlaggedCursor {
            flag_count: self.flag_count,
            last_flag_id: self.last_flag_id,
        }
    }
}

/// Which part of the moderation queue to load: the first `limit` messages,
/// or the `limit` after a place in the queue.
#[derive(Clone, Copy, Debug)]
pub struct FlaggedPage {
    /// Load the messages after this place: the
    /// [`cursor`](FlaggedMessage::cursor) of the last one of the page
    /// before. `None` starts at the top.
    pub before: Option<FlaggedCursor>,
    /// How many messages to load.
    pub limit: u64,
}

impl FlaggedPage {
    /// The `limit` most flagged messages.
    pub fn first(limit: u64) -> Self {
        Self {
            before: None,
            limit,
        }
    }

    /// The `limit` messages after `cursor`.
    pub fn before(cursor: FlaggedCursor, limit: u64) -> Self {
        Self {
            before: Some(cursor),
            limit,
        }
    }
}

/// A short look at the message a reply answers, for showing above the reply.
#[derive(Clone, Debug, Serialize)]
pub struct ReplyPreview {
    /// The answered message's id.
    pub id: i64,
    /// The kind of participant who sent it, such as `user`.
    pub sender_type: String,
    /// The id of the participant who sent it.
    pub sender_id: String,
    /// The message type, such as `text` or `image`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The first 200 characters of the plain text; empty when unsent.
    pub body: String,
    /// How many files it carries.
    pub attachment_count: u64,
    /// When the sender unsent it, if they did.
    pub unsent_at: Option<Timestamp>,
}

impl ReplyPreview {
    pub(crate) fn of(message: &Message, attachment_count: u64) -> Self {
        Self {
            id: message.id,
            sender_type: message.sender_type.clone(),
            sender_id: message.sender_id.clone(),
            kind: message.kind.clone(),
            body: message.body.chars().take(200).collect(),
            attachment_count,
            unsent_at: message.unsent_at,
        }
    }
}

#[derive(Debug, db::FromRow)]
struct ReplyCountRow {
    reply_to_id: i64,
    replies: i64,
}

#[derive(Debug, db::FromRow)]
struct ReactionRow {
    message_id: i64,
    reaction: String,
    people: i64,
    mine: i64,
}

#[derive(Debug, db::FromRow)]
struct FlagCountRow {
    message_id: i64,
    flags: i64,
    last_flag_id: i64,
}

/// One reaction on a message: how many people left it, and whether the
/// person asking is one of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReactionSummary {
    /// The reaction, such as an emoji.
    pub reaction: String,
    /// How many participants left it.
    pub count: u64,
    /// Whether the participant asking left it.
    pub reacted: bool,
}

impl Message {
    /// Who sent the message.
    pub fn sender(&self) -> ParticipantRef {
        ParticipantRef::new(self.sender_type.clone(), self.sender_id.as_str())
    }

    /// Whether `who` sent the message.
    pub fn is_from(&self, who: &impl Messageable) -> bool {
        self.sender() == who.participant_ref()
    }

    /// Whether the sender unsent this message for everyone.
    pub fn is_unsent(&self) -> bool {
        self.unsent_at.is_some()
    }

    /// Whether the sender has edited this message.
    pub fn is_edited(&self) -> bool {
        self.edited_at.is_some()
    }

    /// Whether this message replies to another.
    pub fn is_reply(&self) -> bool {
        self.reply_to_id.is_some()
    }

    /// The files sent with this message, in the order they were attached.
    /// Unsent messages have none.
    pub async fn attachments(&self) -> laravel::Result<Vec<Attachment>> {
        Attachment::query()
            .filter(Attachment::message_id.eq(self.id))
            .order_by(Attachment::id)
            .get()
            .await
    }

    /// How many replies each of `message_ids` has, in one query, leaving out
    /// unsent replies. Messages without replies are left out of the map.
    pub async fn reply_counts(message_ids: &[i64]) -> laravel::Result<HashMap<i64, u64>> {
        if message_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let rows: Vec<ReplyCountRow> = tables::table(prefixed!("messages"))
            .select(("reply_to_id", db::col("*").count().alias("replies")))
            .filter(
                db::col("reply_to_id").is_in(message_ids.to_vec()) & db::col("unsent_at").is_null(),
            )
            .group_by(["reply_to_id"])
            .get()
            .await?;

        Ok(rows
            .into_iter()
            .map(|row| (row.reply_to_id, row.replies as u64))
            .collect())
    }

    /// How many replies this message has, leaving out unsent ones.
    pub async fn reply_count(&self) -> laravel::Result<u64> {
        Ok(Message::reply_counts(&[self.id])
            .await?
            .remove(&self.id)
            .unwrap_or(0))
    }

    /// Replaces an encrypted `body` with its plain text. The crate's own
    /// APIs already do this, so call it only on messages loaded with your own
    /// query, and only once. Plain messages are left as they are.
    ///
    /// Fails when neither `APP_KEY` nor a key in `APP_PREVIOUS_KEYS` can
    /// decrypt the body.
    pub fn decrypt(&mut self) -> laravel::Result<()> {
        if self.is_encrypted {
            self.body = laravel::crypt::decrypt_string(&self.body)?;
        }

        Ok(())
    }

    /// [`decrypt`](Self::decrypt) for a page of messages.
    pub fn decrypt_all(messages: &mut [Message]) -> laravel::Result<()> {
        messages.iter_mut().try_for_each(Message::decrypt)
    }

    async fn ensure_can_react(&self, who: &ParticipantRef, reaction: &str) -> laravel::Result<()> {
        let length = reaction.chars().count();

        if reaction.trim().is_empty() || length > 50 {
            return Err(ChatError::InvalidReaction.into());
        }

        self.ensure_visible_to(who).await
    }

    /// Checks that `who` is in the conversation and can see this message: it
    /// isn't from before they joined or cleared the conversation, and they
    /// didn't delete it for themselves.
    pub(crate) async fn ensure_visible_to(&self, who: &ParticipantRef) -> laravel::Result<()> {
        let participant = Participant::query()
            .filter(Participant::conversation_id.eq(self.conversation_id) & Participant::of(who))
            .first()
            .await?;

        let Some(participant) = participant else {
            return Err(ChatError::NotAParticipant(who.key()).into());
        };

        if !Conversation::can_see(&participant, self).await? {
            return Err(ChatError::MessageNotFound.into());
        }

        Ok(())
    }

    /// The message as it is now, with its body as stored. Until the
    /// transaction this runs in ends, other changes to the message wait, so
    /// what is decided from it still holds when it is written.
    pub(crate) async fn lock(&self) -> laravel::Result<Message> {
        Message::query()
            .filter(Message::id.eq(self.id))
            .lock_for_update()
            .first_or_fail()
            .await
    }

    /// [`lock`](Self::lock), refusing a message that was unsent since this
    /// copy was loaded.
    pub(crate) async fn lock_sent(&self) -> laravel::Result<Message> {
        let current = self.lock().await?;

        if current.is_unsent() {
            return Err(ChatError::MessageUnsent.into());
        }

        Ok(current)
    }

    async fn ensure_participant(&self, who: &ParticipantRef) -> laravel::Result<()> {
        let member = Participant::query()
            .filter(Participant::conversation_id.eq(self.conversation_id) & Participant::of(who))
            .exists()
            .await?;

        if !member {
            return Err(ChatError::NotAParticipant(who.key()).into());
        }

        Ok(())
    }

    fn reaction_condition(&self, who: &ParticipantRef, reaction: &str) -> laravel::db::Condition {
        Reaction::message_id.eq(self.id) & Reaction::by(who) & Reaction::reaction.eq(reaction)
    }

    /// Adds `who`'s reaction. Reacting twice with the same reaction is a no-op.
    /// Returns whether a reaction was added.
    ///
    /// # Errors
    ///
    /// [`ChatError::InvalidReaction`] for an empty or long reaction,
    /// [`ChatError::NotAParticipant`] for someone outside the conversation,
    /// [`ChatError::MessageNotFound`] when they can't see the message, and
    /// [`ChatError::MessageUnsent`] when it was unsent.
    pub async fn react(&self, who: &impl Messageable, reaction: &str) -> laravel::Result<bool> {
        let who = who.participant_ref();
        let reaction = &without_nul(reaction.to_owned());
        self.ensure_can_react(&who, reaction).await?;

        if Reaction::query()
            .filter(self.reaction_condition(&who, reaction))
            .exists()
            .await?
        {
            return Ok(false);
        }

        let created = tables::transaction(async |_| {
            self.lock_sent().await?;
            Participant::lock_member(self.conversation_id, &who).await?;
            create!(Reaction {
                message_id: self.id,
                messageable_type: who.kind.as_str(),
                messageable_id: who.id.to_string(),
                reaction,
            })
            .await
        })
        .await;

        match created {
            Ok(_) => {}
            // A concurrent request added the same reaction first.
            Err(error) if laravel::db::is_unique_violation(&error) => return Ok(false),
            Err(error) => return Err(error),
        }

        dispatch(MessageReactionAdded {
            conversation_id: self.conversation_id,
            message_id: self.id,
            reaction: reaction.to_owned(),
            by: who,
            channel_version: channel_version(self.conversation_id).await?,
        })
        .await?;

        Ok(true)
    }

    /// Removes `who`'s reaction. Returns whether there was one to remove.
    pub async fn unreact(&self, who: &impl Messageable, reaction: &str) -> laravel::Result<bool> {
        let who = who.participant_ref();
        let reaction = &without_nul(reaction.to_owned());

        let deleted = Reaction::query()
            .filter(self.reaction_condition(&who, reaction))
            .delete()
            .await?;

        if deleted == 0 {
            return Ok(false);
        }

        dispatch(MessageReactionRemoved {
            conversation_id: self.conversation_id,
            message_id: self.id,
            reaction: reaction.to_owned(),
            by: who,
            channel_version: channel_version(self.conversation_id).await?,
        })
        .await?;

        Ok(true)
    }

    /// Adds the reaction if `who` hasn't left it, removes it if they have.
    /// Returns `true` when it ends up added.
    pub async fn toggle_reaction(
        &self,
        who: &impl Messageable,
        reaction: &str,
    ) -> laravel::Result<bool> {
        if self.unreact(who, reaction).await? {
            Ok(false)
        } else {
            self.react(who, reaction).await
        }
    }

    /// Whether `who` reacted to this message, with `reaction` or with anything.
    pub async fn has_reacted(
        &self,
        who: &impl Messageable,
        reaction: Option<&str>,
    ) -> laravel::Result<bool> {
        let mut condition = Reaction::message_id.eq(self.id) & Reaction::by(who);

        if let Some(reaction) = reaction {
            condition &= Reaction::reaction.eq(without_nul(reaction.to_owned()));
        }

        Reaction::query().filter(condition).exists().await
    }

    /// Every reaction on this message, oldest first.
    pub async fn reactions(&self) -> laravel::Result<Vec<Reaction>> {
        Reaction::query()
            .filter(Reaction::message_id.eq(self.id))
            .order_by(Reaction::id)
            .get()
            .await
    }

    /// This message's reactions grouped by reaction, as seen by `viewer`.
    pub async fn reaction_summary(
        &self,
        viewer: &impl Messageable,
    ) -> laravel::Result<Vec<ReactionSummary>> {
        let mut all = Message::reaction_summaries(&[self.id], viewer).await?;

        Ok(all.remove(&self.id).unwrap_or_default())
    }

    /// Reaction summaries for a page of messages in one query, keyed by
    /// message id. Messages without reactions are left out of the map.
    pub async fn reaction_summaries(
        message_ids: &[i64],
        viewer: &impl Messageable,
    ) -> laravel::Result<HashMap<i64, Vec<ReactionSummary>>> {
        if message_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let viewer = viewer.participant_ref();
        let (kind, id) = (viewer.kind.as_str(), viewer.id.as_str());
        let mine = db::raw!(
            "count(case when messageable_type = {kind} and messageable_id = {id} then 1 end)"
        );
        // Most used first, then the one that appeared first.
        let rows: Vec<ReactionRow> = tables::table(prefixed!("reactions"))
            .select((
                "message_id",
                "reaction",
                db::col("*").count().alias("people"),
                mine.alias("mine"),
            ))
            .filter(db::col("message_id").is_in(message_ids.to_vec()))
            .group_by(["message_id", "reaction"])
            .order_by(db::raw!("count(*)").desc())
            .order_by(db::raw!("min(id)").asc())
            .get()
            .await?;

        let mut summaries: HashMap<i64, Vec<ReactionSummary>> = HashMap::new();
        for row in rows {
            summaries
                .entry(row.message_id)
                .or_default()
                .push(ReactionSummary {
                    reaction: row.reaction,
                    count: row.people as u64,
                    reacted: row.mine > 0,
                });
        }

        Ok(summaries)
    }

    // ------------------------------------------------------------ edit and unsend

    /// Checks that `who` may change this message: they sent it, they are
    /// still in the conversation, it isn't unsent, and it is inside
    /// `CHAT_EDIT_WINDOW_MINUTES` when that is set.
    async fn ensure_can_change(&self, who: &ParticipantRef) -> laravel::Result<()> {
        if &self.sender() != who {
            return Err(ChatError::NotYourMessage.into());
        }

        if self.is_unsent() {
            return Err(ChatError::MessageUnsent.into());
        }

        let window = laravel::config()
            .get::<ChatConfig>()
            .map_or(0, |config| config.edit_window_minutes);

        if window > 0 {
            let age = laravel::now()
                .timestamp()
                .duration_since(self.created_at)
                .as_secs();

            if age > (window as i64).saturating_mul(60) {
                return Err(ChatError::EditWindowClosed.into());
            }
        }

        self.ensure_participant(who).await
    }

    /// Replaces the text of a message `who` sent, and sets
    /// [`edited_at`](Self::edited_at). Only the sender may edit, and only
    /// while they are in the conversation; `CHAT_EDIT_WINDOW_MINUTES` can
    /// limit how long after sending. Returns whether the text changed: the
    /// same text again is a no-op. Broadcasts [`MessageEdited`].
    ///
    /// This works from the message as it is in the database, not as it was
    /// when this copy was loaded, and updates this copy to match. A message
    /// that was unsent or removed in between stays that way
    /// ([`ChatError::MessageUnsent`]).
    pub async fn edit(
        &mut self,
        who: &impl Messageable,
        body: impl Into<String>,
    ) -> laravel::Result<bool> {
        let who = who.participant_ref();
        let body = without_nul(body.into());

        if body.trim().is_empty() {
            return Err(ChatError::EmptyMessage.into());
        }

        self.ensure_can_change(&who).await?;

        let encrypt = laravel::config()
            .get::<ChatConfig>()
            .is_some_and(|config| config.encrypt_messages);
        let stored_body = if encrypt {
            laravel::crypt::encrypt_string(&body)?
        } else {
            body.clone()
        };

        let changed = tables::transaction(async |_| {
            let mut current = self.lock_sent().await?;
            current.decrypt()?;
            Participant::lock_member(self.conversation_id, &who).await?;
            *self = current;

            if body == self.body {
                return Ok(false);
            }

            update!(self {
                body: stored_body,
                is_encrypted: encrypt,
                edited_at: laravel::now().timestamp(),
            })
            .await?;

            Ok(true)
        })
        .await?;

        if !changed {
            return Ok(false);
        }
        self.body = body;

        dispatch(MessageEdited {
            conversation_id: self.conversation_id,
            message_id: self.id,
            message: self.clone(),
            channel_version: channel_version(self.conversation_id).await?,
        })
        .await?;

        Ok(true)
    }

    /// Unsends a message `who` sent, for everyone: its body and data are
    /// emptied, its reactions removed and its attachments deleted from
    /// storage, while the row stays so clients can show "message unsent" in
    /// its place. Replies to it keep their `reply_to_id`. The same rules as
    /// [`edit`](Self::edit) apply. Unsent messages don't count as unread,
    /// and bots don't see them. Broadcasts [`MessageUnsent`].
    ///
    /// Flags stay, so moderators can see a flagged message was unsent, but
    /// its text is gone. Pins and mentions go.
    pub async fn unsend(&mut self, who: &impl Messageable) -> laravel::Result<()> {
        let who = who.participant_ref();
        self.ensure_can_change(&who).await?;

        if !self.empty(Some(&who)).await? {
            return Err(ChatError::MessageUnsent.into());
        }

        dispatch(MessageUnsent {
            conversation_id: self.conversation_id,
            message_id: self.id,
            by: who,
            channel_version: channel_version(self.conversation_id).await?,
        })
        .await
    }

    /// Removes the message for everyone, as a moderator: it is emptied
    /// like an [unsent](Self::unsend) message and also gets
    /// [`removed_at`](Self::removed_at). Returns whether it was newly
    /// removed; removing it again is a no-op.
    ///
    /// Unlike `unsend`, this checks nothing: not who sent the message,
    /// whether they are still a member, or the edit window. Who may
    /// moderate is up to the application, so call it only from code that
    /// has checked that. Flags stay, for the record, but a removed message
    /// leaves [`most_flagged`](Self::most_flagged). Broadcasts
    /// [`MessageRemoved`], which doesn't say who removed it.
    pub async fn remove(&mut self) -> laravel::Result<bool> {
        if !self.empty(None).await? {
            return Ok(false);
        }

        dispatch(MessageRemoved {
            conversation_id: self.conversation_id,
            message_id: self.id,
            channel_version: channel_version(self.conversation_id).await?,
        })
        .await?;

        Ok(true)
    }

    /// Empties the message for everyone, keeping its row: body, data, where
    /// it was saved from, reactions, attachments (and their files), pins and mentions go.
    /// `sender` unsends it, and must still be a member. With `None` it is
    /// removed, which also stamps `removed_at`. Returns whether there was anything
    /// to do: a removed message can't be unsent or removed again, and an
    /// unsent one can only be removed.
    async fn empty(&mut self, sender: Option<&ParticipantRef>) -> laravel::Result<bool> {
        let removed = sender.is_none();
        let now = laravel::now().timestamp();
        let removed_at = removed.then_some(now);

        let emptied = tables::transaction(async |_| {
            // This copy may be older than another request's change.
            let current = self.lock().await?;
            if let Some(sender) = sender {
                Participant::lock_member(self.conversation_id, sender).await?;
            }
            *self = current;
            if self.removed_at.is_some() || (self.is_unsent() && !removed) {
                return Ok(None);
            }

            let attachments = self.attachments().await?;
            let unsent_at = self.unsent_at.unwrap_or(now);

            update!(self {
                body: "",
                is_encrypted: false,
                data: None::<serde_json::Value>,
                saved_from: None::<SavedFrom>,
                unsent_at: unsent_at,
                removed_at: removed_at,
            })
            .await?;

            Reaction::query()
                .filter(Reaction::message_id.eq(self.id))
                .delete()
                .await?;

            Attachment::query()
                .filter(Attachment::message_id.eq(self.id))
                .delete()
                .await?;

            // An emptied message is no longer pinned, and mentions nobody.
            MessagePin::query()
                .filter(MessagePin::message_id.eq(self.id))
                .delete()
                .await?;
            Mention::query()
                .filter(Mention::message_id.eq(self.id))
                .delete()
                .await?;

            Ok(Some(attachments))
        })
        .await?;

        let Some(attachments) = emptied else {
            return Ok(false);
        };
        Attachment::delete_files(&attachments).await;

        Ok(true)
    }

    // ------------------------------------------------------------ delete for me

    /// Deletes the message for `who` alone: it drops out of their message
    /// list and unread counts, and everyone else still sees it. Anyone in
    /// the conversation can do this to any message, their own included.
    /// Returns whether it was newly deleted.
    pub async fn delete_for(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();
        self.ensure_participant(&who).await?;

        if self.is_deleted_for(&who).await? {
            return Ok(false);
        }

        let created = create!(MessageDeletion {
            message_id: self.id,
            messageable_type: who.kind.as_str(),
            messageable_id: who.id.to_string(),
        })
        .await;

        match created {
            Ok(_) => {}
            Err(error) if laravel::db::is_unique_violation(&error) => return Ok(false),
            Err(error) => return Err(error),
        }

        dispatch(MessageDeletedForParticipant {
            conversation_id: self.conversation_id,
            message_id: self.id,
            participant: who,
        })
        .await?;

        Ok(true)
    }

    /// Undoes [`delete_for`](Self::delete_for). Returns whether there was a
    /// deletion to undo.
    pub async fn restore_for(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let deleted = MessageDeletion::query()
            .filter(MessageDeletion::message_id.eq(self.id) & MessageDeletion::by(who))
            .delete()
            .await?;

        if deleted == 0 {
            return Ok(false);
        }

        dispatch(MessageRestoredForParticipant {
            conversation_id: self.conversation_id,
            message_id: self.id,
            participant: who.participant_ref(),
        })
        .await?;

        Ok(true)
    }

    /// Whether `who` deleted this message for themselves.
    pub async fn is_deleted_for(&self, who: &impl Messageable) -> laravel::Result<bool> {
        MessageDeletion::query()
            .filter(MessageDeletion::message_id.eq(self.id) & MessageDeletion::by(who))
            .exists()
            .await
    }

    /// A subquery of the ids of the messages `who` deleted for themselves.
    pub(crate) fn deleted_ids_for(who: &ParticipantRef) -> db::Builder {
        tables::table(prefixed!("message_deletions"))
            .select(["message_id"])
            .filter(
                db::col("messageable_type").eq(who.kind.as_str())
                    & db::col("messageable_id").eq(who.id.as_str()),
            )
    }

    // ------------------------------------------------------------ save to notes

    /// Copies the message into `who`'s conversation with themselves, which
    /// is started if needed, and returns the copy. `who` must be able to see
    /// the message.
    ///
    /// The copy is an ordinary message from `who`, with the text, type,
    /// `data` and files of the original as they are now, and
    /// [`saved_from`](Self::saved_from) says where it came from. It stays as
    /// it is when the original is edited, unsent or removed, or when `who`
    /// leaves that conversation. Nobody else is told. Reactions, mentions
    /// and the message it replied to aren't copied. Saving again makes
    /// another copy.
    ///
    /// # Errors
    ///
    /// [`ChatError::NotAParticipant`] for someone outside the conversation,
    /// [`ChatError::MessageNotFound`] when they can't see the message,
    /// [`ChatError::MessageUnsent`] when it was unsent, and
    /// [`ChatError::AlreadyInNotes`] when it is in their notes to begin with.
    pub async fn save_to_notes(&self, who: &impl Messageable) -> laravel::Result<Message> {
        let who = who.participant_ref();
        let conversation = Conversation::find_or_fail(self.conversation_id).await?;

        let Some(original) = conversation.visible_message(&who, self.id).await? else {
            return Err(ChatError::MessageNotFound.into());
        };
        if original.is_unsent() {
            return Err(ChatError::MessageUnsent.into());
        }
        if conversation.direct_key == Some(Conversation::direct_key_for(&who, &who)) {
            return Err(ChatError::AlreadyInNotes.into());
        }

        let attachments = original.attachments().await?;
        let mut notes = Conversation::find_or_start_direct(&who, &who).await?;
        let participant = notes.require_participation(&who).await?;
        let files = crate::attachments::copy_all(notes.id, &attachments).await?;

        let saved_from = SavedFrom {
            conversation_id: original.conversation_id,
            message_id: original.id,
            sender_type: original.sender_type,
            sender_id: original.sender_id,
            sent_at: original.created_at,
        };
        let mut copy = OutgoingMessage::text(original.body).kind(original.kind);
        copy.data = original.data;

        notes
            .deliver(&participant, copy, files, Some(saved_from))
            .await
    }

    // ------------------------------------------------------------ flags

    /// Reports the message on behalf of `who`, with an optional reason of up
    /// to 500 characters. People can't flag their own messages, and flagging
    /// twice keeps the first report. They must be able to see the message
    /// ([`ChatError::MessageNotFound`] otherwise). Returns whether a flag was
    /// added.
    pub async fn flag(
        &self,
        who: &impl Messageable,
        reason: Option<&str>,
    ) -> laravel::Result<bool> {
        let who = who.participant_ref();
        let reason = reason.map(|reason| without_nul(reason.to_owned()));
        let reason = reason.as_deref().map(str::trim).filter(|r| !r.is_empty());

        if reason.is_some_and(|r| r.chars().count() > 500) {
            return Err(ChatError::InvalidFlagReason.into());
        }

        if self.sender() == who {
            return Err(ChatError::CannotFlagOwnMessage.into());
        }

        self.ensure_visible_to(&who).await?;

        if self.is_flagged_by(&who).await? {
            return Ok(false);
        }

        let created = tables::transaction(async |_| {
            self.lock().await?;
            create!(MessageFlag {
                message_id: self.id,
                messageable_type: who.kind.as_str(),
                messageable_id: who.id.to_string(),
                reason: reason.map(str::to_owned),
            })
            .await?;
            self.count_flags().await
        })
        .await;

        match created {
            Ok(_) => {}
            Err(error) if laravel::db::is_unique_violation(&error) => return Ok(false),
            Err(error) => return Err(error),
        }

        MessageFlagged {
            conversation_id: self.conversation_id,
            message_id: self.id,
            by: who,
            reason: reason.map(str::to_owned),
        }
        .dispatch()
        .await?;

        Ok(true)
    }

    /// Stores how many flags the message has and which is the newest, for
    /// [`most_flagged`](Self::most_flagged). `updated_at` stays, since the
    /// message itself didn't change.
    async fn count_flags(&self) -> laravel::Result<()> {
        let id = self.id;
        Sql::new(
            "UPDATE chat_messages SET
               flag_count = (SELECT COUNT(*) FROM chat_message_flags WHERE message_id = {id}),
               last_flag_id = (SELECT MAX(id) FROM chat_message_flags WHERE message_id = {id})
             WHERE id = {id}",
        )
        .bind("id", id)
        .query()?
        .update()
        .await?;

        Ok(())
    }

    /// Withdraws `who`'s flag. Returns whether there was one.
    pub async fn unflag(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();

        let deleted = tables::transaction(async |_| {
            self.lock().await?;
            let deleted = MessageFlag::query()
                .filter(MessageFlag::message_id.eq(self.id) & MessageFlag::by(&who))
                .delete()
                .await?;
            if deleted > 0 {
                self.count_flags().await?;
            }
            Ok(deleted)
        })
        .await?;

        if deleted == 0 {
            return Ok(false);
        }

        MessageUnflagged {
            conversation_id: self.conversation_id,
            message_id: self.id,
            by: who,
        }
        .dispatch()
        .await?;

        Ok(true)
    }

    /// Flags `who` if they haven't flagged the message, unflags if they have.
    /// Returns `true` when it ends up flagged.
    pub async fn toggle_flag(&self, who: &impl Messageable) -> laravel::Result<bool> {
        if self.unflag(who).await? {
            Ok(false)
        } else {
            self.flag(who, None).await
        }
    }

    /// Whether `who` has flagged this message.
    pub async fn is_flagged_by(&self, who: &impl Messageable) -> laravel::Result<bool> {
        MessageFlag::query()
            .filter(MessageFlag::message_id.eq(self.id) & MessageFlag::by(who))
            .exists()
            .await
    }

    /// Whether anyone has flagged this message.
    pub async fn is_flagged(&self) -> laravel::Result<bool> {
        MessageFlag::query()
            .filter(MessageFlag::message_id.eq(self.id))
            .exists()
            .await
    }

    /// Every flag on this message, oldest first.
    pub async fn flags(&self) -> laravel::Result<Vec<MessageFlag>> {
        MessageFlag::query()
            .filter(MessageFlag::message_id.eq(self.id))
            .order_by(MessageFlag::id)
            .get()
            .await
    }

    /// Which of `message_ids` `viewer` has flagged, in one query.
    pub async fn flagged_by(
        message_ids: &[i64],
        viewer: &impl Messageable,
    ) -> laravel::Result<HashSet<i64>> {
        if message_ids.is_empty() {
            return Ok(HashSet::new());
        }

        let flags = MessageFlag::query()
            .filter(MessageFlag::message_id.is_in(message_ids.to_vec()) & MessageFlag::by(viewer))
            .get()
            .await?;

        Ok(flags.into_iter().map(|flag| flag.message_id).collect())
    }

    /// A moderation queue: messages flagged by at least `min_flags` people,
    /// most flagged first, then most recently flagged. Messages already
    /// [removed](Self::remove) are left out. Not exposed as a route, since
    /// who may moderate is up to the application.
    ///
    /// Someone flagging a message moves it up, so a message can be missing
    /// from later pages, or come twice; start from the top again now and then.
    pub async fn most_flagged(
        min_flags: i64,
        page: FlaggedPage,
    ) -> laravel::Result<Vec<FlaggedMessage>> {
        let limit = i64::try_from(page.limit).unwrap_or(i64::MAX);
        let before = page.before.unwrap_or(FlaggedCursor {
            flag_count: i64::MAX,
            last_flag_id: i64::MAX,
        });
        let (flags, flag_id) = (before.flag_count, before.last_flag_id);

        let rows = Sql::new(
            "SELECT id AS message_id, flag_count AS flags, last_flag_id
             FROM chat_messages
             WHERE flag_count > 0 AND removed_at IS NULL
               AND flag_count >= {min_flags}
               AND flag_count <= {flags}
               AND (flag_count < {flags} OR last_flag_id < {flag_id})
             ORDER BY flag_count DESC, last_flag_id DESC
             LIMIT {limit}",
        )
        .bind("min_flags", min_flags)
        .bind("flags", flags)
        .bind("flag_id", flag_id)
        .bind("limit", limit)
        .query()?
        .select_as::<FlagCountRow>()
        .await?;

        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let ids: Vec<i64> = rows.iter().map(|row| row.message_id).collect();
        let mut loaded = Message::query()
            .filter(Message::id.is_in(ids))
            .get()
            .await?;
        Message::decrypt_all(&mut loaded)?;

        let mut messages: HashMap<i64, Message> = loaded
            .into_iter()
            .map(|message| (message.id, message))
            .collect();

        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let message = messages.remove(&row.message_id)?;
                Some(FlaggedMessage {
                    message,
                    flag_count: row.flags,
                    last_flag_id: row.last_flag_id,
                })
            })
            .collect())
    }
}
