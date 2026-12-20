use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::broadcasting::dispatch;
use crate::events::{
    MessageDeletedForParticipant, MessageFlagged, MessageReactionAdded, MessageReactionRemoved,
    MessageRestoredForParticipant, MessageUnflagged,
};
use crate::models::{MessageDeletion, MessageFlag, Participant, Reaction};
use crate::{ChatError, Messageable, ParticipantRef};

#[model(table = "chat_messages")]
pub struct Message {
    pub id: i64,
    pub conversation_id: i64,
    pub sender_type: String,
    pub sender_id: i64,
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
    pub data: Option<serde_json::Value>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A message with how many people flagged it, for a moderation queue.
#[derive(Clone, Debug, Serialize)]
pub struct FlaggedMessage {
    #[serde(flatten)]
    pub message: Message,
    pub flag_count: i64,
}

#[derive(Debug, db::FromRow)]
struct FlagCountRow {
    message_id: i64,
    flags: i64,
}

/// One reaction on a message: how many people left it, and whether the
/// person asking is one of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReactionSummary {
    pub reaction: String,
    pub count: u64,
    pub reacted: bool,
}

impl Message {
    pub fn sender(&self) -> ParticipantRef {
        ParticipantRef::new(self.sender_type.clone(), self.sender_id)
    }

    pub fn is_from(&self, who: &impl Messageable) -> bool {
        self.sender() == who.participant_ref()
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

        self.ensure_participant(who).await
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
    pub async fn react(&self, who: &impl Messageable, reaction: &str) -> laravel::Result<bool> {
        let who = who.participant_ref();
        self.ensure_can_react(&who, reaction).await?;

        if Reaction::query()
            .filter(self.reaction_condition(&who, reaction))
            .exists()
            .await?
        {
            return Ok(false);
        }

        let created = create!(Reaction {
            message_id: self.id,
            messageable_type: who.kind.as_str(),
            messageable_id: who.id,
            reaction,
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
        })
        .await?;

        Ok(true)
    }

    /// Removes `who`'s reaction. Returns whether there was one to remove.
    pub async fn unreact(&self, who: &impl Messageable, reaction: &str) -> laravel::Result<bool> {
        let who = who.participant_ref();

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
            condition &= Reaction::reaction.eq(reaction);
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
        let reactions = Reaction::query()
            .filter(Reaction::message_id.is_in(message_ids.to_vec()))
            .order_by(Reaction::id)
            .get()
            .await?;

        // message id -> reaction -> (count, reacted, first seen order)
        let mut grouped: HashMap<i64, BTreeMap<String, (u64, bool, usize)>> = HashMap::new();

        for (order, reaction) in reactions.iter().enumerate() {
            let entry = grouped
                .entry(reaction.message_id)
                .or_default()
                .entry(reaction.reaction.clone())
                .or_insert((0, false, order));

            entry.0 += 1;
            entry.1 |= reaction.who() == viewer;
        }

        Ok(grouped
            .into_iter()
            .map(|(message_id, by_reaction)| {
                let mut summaries: Vec<_> = by_reaction.into_iter().collect();
                // Most used first, then the one that appeared first.
                summaries.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.2.cmp(&b.1.2)));

                let summaries = summaries
                    .into_iter()
                    .map(|(reaction, (count, reacted, _))| ReactionSummary {
                        reaction,
                        count,
                        reacted,
                    })
                    .collect();

                (message_id, summaries)
            })
            .collect())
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
            messageable_id: who.id,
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

    pub async fn is_deleted_for(&self, who: &impl Messageable) -> laravel::Result<bool> {
        MessageDeletion::query()
            .filter(MessageDeletion::message_id.eq(self.id) & MessageDeletion::by(who))
            .exists()
            .await
    }

    /// A subquery of the ids of the messages `who` deleted for themselves.
    pub(crate) fn deleted_ids_for(who: &ParticipantRef) -> db::Builder {
        db::table("chat_message_deletions")
            .select(["message_id"])
            .filter(
                db::col("messageable_type").eq(who.kind.as_str())
                    & db::col("messageable_id").eq(who.id),
            )
    }

    // ------------------------------------------------------------ flags

    /// Reports the message on behalf of `who`, with an optional reason of up
    /// to 500 characters. People can't flag their own messages, and flagging
    /// twice keeps the first report. Returns whether a flag was added.
    pub async fn flag(
        &self,
        who: &impl Messageable,
        reason: Option<&str>,
    ) -> laravel::Result<bool> {
        let who = who.participant_ref();
        let reason = reason.map(str::trim).filter(|r| !r.is_empty());

        if reason.is_some_and(|r| r.chars().count() > 500) {
            return Err(ChatError::InvalidFlagReason.into());
        }

        if self.sender() == who {
            return Err(ChatError::CannotFlagOwnMessage.into());
        }

        self.ensure_participant(&who).await?;

        if self.is_flagged_by(&who).await? {
            return Ok(false);
        }

        let created = create!(MessageFlag {
            message_id: self.id,
            messageable_type: who.kind.as_str(),
            messageable_id: who.id,
            reason: reason.map(str::to_owned),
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

    /// Withdraws `who`'s flag. Returns whether there was one.
    pub async fn unflag(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();

        let deleted = MessageFlag::query()
            .filter(MessageFlag::message_id.eq(self.id) & MessageFlag::by(&who))
            .delete()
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
    /// most flagged first, then most recently flagged. Not exposed as a
    /// route, since who may moderate is up to the application.
    pub async fn most_flagged(min_flags: i64, limit: i64) -> laravel::Result<Vec<FlaggedMessage>> {
        let rows = db::query!(
            "SELECT message_id, COUNT(*) AS flags
             FROM chat_message_flags
             GROUP BY message_id
             HAVING COUNT(*) >= {min_flags}
             ORDER BY COUNT(*) DESC, MAX(id) DESC
             LIMIT {limit}"
        )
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
                })
            })
            .collect())
    }
}
