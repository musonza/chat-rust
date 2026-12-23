use std::collections::HashSet;

use laravel::model::{create, model};
use laravel::time::Timestamp;

use crate::broadcasting::{channel_version, dispatch};
use crate::events::{MessagePinned, MessageUnpinned};
use crate::models::{Conversation, Message, Participant};
use crate::tables::{self, with_table};
use crate::{MessagePage, Messageable, ParticipantRef};

macro_rules! message_pin {
    ($($options:tt)*) => {
        /// A message pinned in its conversation, for everyone in it.
        #[model($($options)*)]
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
    };
}
with_table!("message_pins", message_pin);

impl MessagePin {
    /// Who pinned the message.
    pub fn pinned_by(&self) -> ParticipantRef {
        ParticipantRef::new(self.pinned_by_type.clone(), self.pinned_by_id.as_str())
    }
}

impl Message {
    /// Pins the message for everyone in the conversation. Any member who
    /// can see it may pin it; an unsent message can't be pinned. Returns
    /// whether it was newly pinned. Broadcasts [`MessagePinned`].
    pub async fn pin(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();
        self.ensure_visible_to(&who).await?;

        if self.is_pinned().await? {
            return Ok(false);
        }

        let created = tables::transaction(async |_| {
            self.lock_sent().await?;
            Participant::lock_member(self.conversation_id, &who).await?;
            create!(MessagePin {
                conversation_id: self.conversation_id,
                message_id: self.id,
                pinned_by_type: who.kind.as_str(),
                pinned_by_id: who.id.to_string(),
            })
            .await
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
            channel_version: channel_version(self.conversation_id).await?,
        })
        .await?;

        Ok(true)
    }

    /// Unpins the message. Any member who can see it may unpin it. Returns
    /// whether it was pinned. Broadcasts [`MessageUnpinned`].
    pub async fn unpin(&self, who: &impl Messageable) -> laravel::Result<bool> {
        let who = who.participant_ref();
        self.ensure_visible_to(&who).await?;

        let deleted = tables::transaction(async |_| {
            Participant::lock_member(self.conversation_id, &who).await?;
            MessagePin::query()
                .filter(MessagePin::message_id.eq(self.id))
                .delete()
                .await
        })
        .await?;

        if deleted == 0 {
            return Ok(false);
        }

        dispatch(MessageUnpinned {
            conversation_id: self.conversation_id,
            message_id: self.id,
            by: who,
            channel_version: channel_version(self.conversation_id).await?,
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
    /// The pinned messages `who` can see, most recently pinned first, a page
    /// at a time. Messages they cleared or deleted for themselves are left
    /// out.
    ///
    /// `page.before` is the id of the last message of the page before. If
    /// that message has been unpinned since, its place is gone and the list
    /// starts at the top again.
    pub async fn pinned_messages(
        &self,
        who: &impl Messageable,
        page: MessagePage,
    ) -> laravel::Result<Vec<Message>> {
        let participant = self.require_participation(who).await?;

        let mut listed = MessagePin::conversation_id.eq(self.id)
            & MessagePin::message_id.gt(participant.cleared_through_message_id.unwrap_or(0))
            & MessagePin::message_id.is_not_in(Message::deleted_ids_for(&participant.who()));
        if let Some(message_id) = page.before
            && let Some(pin) = MessagePin::first_where(
                MessagePin::message_id.eq(message_id) & MessagePin::conversation_id.eq(self.id),
            )
            .await?
        {
            listed &= MessagePin::id.lt(pin.id);
        }

        let ids: Vec<i64> = MessagePin::query()
            .filter(listed)
            .order_by(MessagePin::id.desc())
            .limit(page.limit)
            .get()
            .await?
            .into_iter()
            .map(|pin| pin.message_id)
            .collect();

        if ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut messages = Message::query()
            .filter(Message::id.is_in(ids.clone()))
            .get()
            .await?;

        Message::decrypt_all(&mut messages)?;
        messages.sort_by_key(|message| ids.iter().position(|id| *id == message.id));

        Ok(messages)
    }
}
