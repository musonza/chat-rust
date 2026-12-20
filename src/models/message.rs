use std::collections::{BTreeMap, HashMap};

use laravel::model::{create, model};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::events::{MessageReactionAdded, MessageReactionRemoved};
use crate::models::{Participant, Reaction};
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

        MessageReactionAdded {
            conversation_id: self.conversation_id,
            message_id: self.id,
            reaction: reaction.to_owned(),
            by: who,
        }
        .dispatch()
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

        MessageReactionRemoved {
            conversation_id: self.conversation_id,
            message_id: self.id,
            reaction: reaction.to_owned(),
            by: who,
        }
        .dispatch()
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
            condition = condition & Reaction::reaction.eq(reaction);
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
}
