use std::collections::HashSet;

use laravel::model::{create, model};
use laravel::time::Timestamp;

use crate::broadcasting::dispatch;
use crate::events::{MessagePinned, MessageUnpinned};
use crate::models::{Conversation, Message};
use crate::{ChatError, Messageable, ParticipantRef};

/// A message pinned in its conversation, for everyone in it.
#[model(table = "chat_message_pins")]
pub struct MessagePin {
    /// The row's id.
    pub id: i64,
    /// The conversation the message is pinned in.
    pub conversation_id: i64,
    /// The pinned message.
    pub message_id: i64,
    /// The type of the participant who pinned it.
    pub pinned_by_type: String,
    /// The id of the participant who pinned it.
    pub pinned_by_id: String,
    /// When it was pinned.
    pub created_at: Timestamp,
    /// When the row was last changed.
    pub updated_at: Timestamp,
}

impl MessagePin {
    /// Who pinned the message.
    pub fn pinned_by(&self) -> ParticipantRef {
        ParticipantRef::new(self.pinned_by_type.clone(), self.pinned_by_id.as_str())
    }
}

impl Message {
    /// Pins the message for everyone in the conversation. Any member may
    /// pin; an unsent message can't be pinned. Returns whether it was newly
    /// pinned. Broadcasts [`MessagePinned`].
    pub async fn pin(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();
        self.ensure_participant(&who).await?;

        if self.is_unsent() {
            return Err(ChatError::MessageUnsent.into());
        }

        if self.is_pinned().await? {
            return Ok(false);
        }

        let created = create!(MessagePin {
            conversation_id: self.conversation_id,
            message_id: self.id,
            pinned_by_type: who.kind.as_str(),
            pinned_by_id: who.id.to_string(),
        })
        .await;

        match created {
            Ok(_) => {}
            Err(error) if laravel::db::is_unique_violation(&error) => return Ok(false),
            Err(error) => return Err(error),
        }

        dispatch(MessagePinned {
            conversation_id: self.conversation_id,
            message_id: self.id,
            by: who,
        })
        .await?;

        Ok(true)
    }

    /// Unpins the message. Any member may unpin. Returns whether it was
    /// pinned. Broadcasts [`MessageUnpinned`].
    pub async fn unpin(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();
        self.ensure_participant(&who).await?;

        let deleted = MessagePin::query()
            .filter(MessagePin::message_id.eq(self.id))
            .delete()
            .await?;

        if deleted == 0 {
            return Ok(false);
        }

        dispatch(MessageUnpinned {
            conversation_id: self.conversation_id,
            message_id: self.id,
            by: who,
        })
        .await?;

        Ok(true)
    }

    /// Whether the message is pinned in its conversation.
    pub async fn is_pinned(&self) -> laravel::Result<bool> {
        MessagePin::query()
            .filter(MessagePin::message_id.eq(self.id))
            .exists()
            .await
    }

    /// Which of `message_ids` are pinned, in one query. For building
    /// message lists.
    pub async fn pinned_among(message_ids: &[i64]) -> laravel::Result<HashSet<i64>> {
        if message_ids.is_empty() {
            return Ok(HashSet::new());
        }

        let pins = MessagePin::query()
            .filter(MessagePin::message_id.is_in(message_ids.to_vec()))
            .get()
            .await?;

        Ok(pins.into_iter().map(|pin| pin.message_id).collect())
    }
}

impl Conversation {
    /// The pinned messages `who` can see, most recently pinned first.
    /// Messages they cleared or deleted for themselves are left out.
    pub async fn pinned_messages(&self, who: &impl Messageable) -> laravel::Result<Vec<Message>> {
        let participant = self.require_participation(who).await?;

        let pins = MessagePin::query()
            .filter(MessagePin::conversation_id.eq(self.id))
            .order_by(MessagePin::id.desc())
            .get()
            .await?;

        if pins.is_empty() {
            return Ok(Vec::new());
        }

        let ids: Vec<i64> = pins.iter().map(|pin| pin.message_id).collect();
        let mut messages = Message::query()
            .filter(
                Message::id.is_in(ids.clone())
                    & Message::id.gt(participant.cleared_through_message_id.unwrap_or(0))
                    & Message::id.is_not_in(Message::deleted_ids_for(&participant.who())),
            )
            .get()
            .await?;

        Message::decrypt_all(&mut messages)?;
        messages.sort_by_key(|message| ids.iter().position(|id| *id == message.id));

        Ok(messages)
    }
}
