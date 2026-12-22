use std::collections::HashMap;

use laravel::db::Condition;
use laravel::model::{model, row};
use laravel::time::Timestamp;

use crate::models::{Conversation, Message, MessagePage, Participant};
use crate::tables::{Sql, prefixed, with_table_name};
use crate::{Messageable, ParticipantRef};

macro_rules! mention {
    ($table:tt) => {
        /// One participant mentioned in one message.
        #[model(table = $table)]
        pub struct Mention {
            /// The row's id.
            pub id: i64,
            /// The conversation the message is in.
            pub conversation_id: i64,
            /// The message that mentions someone.
            pub message_id: i64,
            /// The mentioned participant's type, as in [`ParticipantRef::kind`].
            pub messageable_type: String,
            /// The mentioned participant's id.
            pub messageable_id: String,
            /// When the message was sent.
            pub created_at: Timestamp,
            /// When the row was last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table_name!("mentions", mention);

impl Mention {
    /// Who is mentioned.
    pub fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.messageable_type.clone(), self.messageable_id.as_str())
    }

    /// Mentions of `who`.
    pub fn of(who: &impl Messageable) -> Condition {
        let who = who.participant_ref();

        Mention::messageable_type.eq(who.kind) & Mention::messageable_id.eq(who.id.as_str())
    }

    /// Stores the mentions of a message just sent, and returns who was
    /// mentioned. People who aren't in the conversation, the sender, and
    /// repeats are skipped.
    pub(crate) async fn store(
        message: &Message,
        people: &[ParticipantRef],
    ) -> laravel::Result<Vec<ParticipantRef>> {
        let mut candidates = Participant::members_among(message.conversation_id, people).await?;
        candidates.remove(&message.sender());

        // In the order given; `remove` also skips repeats.
        let mentioned: Vec<ParticipantRef> = people
            .iter()
            .filter(|who| candidates.remove(*who))
            .cloned()
            .collect();

        Mention::insert(mentioned.iter().map(|who| {
            row!(Mention {
                conversation_id: message.conversation_id,
                message_id: message.id,
                messageable_type: who.kind.as_str(),
                messageable_id: who.id.to_string(),
            })
        }))
        .await?;

        Ok(mentioned)
    }
}

impl Message {
    /// Who the message mentions, in the order they were mentioned.
    pub async fn mentions(&self) -> laravel::Result<Vec<ParticipantRef>> {
        Ok(Mention::query()
            .filter(Mention::message_id.eq(self.id))
            .order_by(Mention::id)
            .get()
            .await?
            .iter()
            .map(Mention::who)
            .collect())
    }

    /// Who each of `message_ids` mentions, in one query. Messages that
    /// mention nobody are left out of the map.
    pub async fn mentions_among(
        message_ids: &[i64],
    ) -> laravel::Result<HashMap<i64, Vec<ParticipantRef>>> {
        let mut by_message: HashMap<i64, Vec<ParticipantRef>> = HashMap::new();

        if message_ids.is_empty() {
            return Ok(by_message);
        }

        let mentions = Mention::query()
            .filter(Mention::message_id.is_in(message_ids.to_vec()))
            .order_by(Mention::id)
            .get()
            .await?;

        for mention in mentions {
            by_message
                .entry(mention.message_id)
                .or_default()
                .push(mention.who());
        }

        Ok(by_message)
    }
}

impl Conversation {
    /// How many messages that mention `who` they have not read yet, leaving
    /// out any they deleted for themselves and any that were unsent. Counting
    /// stops at [`MAX_UNREAD_COUNT`](crate::MAX_UNREAD_COUNT).
    pub async fn unread_mention_count(&self, who: &impl Messageable) -> laravel::Result<u64> {
        let participant = self.require_participation(who).await?;
        let me = participant.who();

        let ids = Message::query()
            .filter(
                Message::conversation_id.eq(self.id)
                    & Message::id.gt(participant.seen_through())
                    & Message::unsent_at.is_null()
                    & Message::id.is_in(mentioned_ids(&me, self.id))
                    & Message::id.is_not_in(Message::deleted_ids_for(&me)),
            )
            .limit(crate::MAX_UNREAD_COUNT)
            .pluck(Message::id)
            .await?;

        Ok(ids.len() as u64)
    }
}

/// The ids of messages in a conversation that mention `who`.
fn mentioned_ids(who: &ParticipantRef, conversation_id: i64) -> laravel::db::Builder {
    laravel::db::table(prefixed!("mentions"))
        .select(["message_id"])
        .filter(
            laravel::db::col("messageable_type").eq(who.kind.as_str())
                & laravel::db::col("messageable_id").eq(who.id.as_str())
                & laravel::db::col("conversation_id").eq(conversation_id),
        )
}

#[derive(Debug, laravel::db::FromRow)]
struct IdRow {
    id: i64,
}

/// Messages that mention `who`, newest first, across the conversations they
/// are still in: an "@ mentions" feed. Messages from before they cleared a
/// conversation, ones they deleted for themselves, and unsent ones are left
/// out. `page.before` pages back by message id.
pub async fn mentions_of(
    who: &impl Messageable,
    page: MessagePage,
) -> laravel::Result<Vec<Message>> {
    let me = who.participant_ref();
    let (kind, id) = (me.kind.as_str(), me.id.as_str());
    let before = page.before.unwrap_or(i64::MAX);
    let limit = i64::try_from(page.limit).unwrap_or(i64::MAX);

    let rows = Sql::new(
        "SELECT m.id AS id
         FROM chat_mentions x
         JOIN chat_messages m ON m.id = x.message_id
         JOIN chat_participants p ON p.conversation_id = x.conversation_id
           AND p.messageable_type = x.messageable_type
           AND p.messageable_id = x.messageable_id
         WHERE x.messageable_type = {kind}
           AND x.messageable_id = {id}
           AND m.id < {before}
           AND m.id > COALESCE(p.cleared_through_message_id, 0)
           AND m.unsent_at IS NULL
           AND m.id NOT IN (
             SELECT d.message_id FROM chat_message_deletions d
             WHERE d.messageable_type = {kind} AND d.messageable_id = {id}
           )
         ORDER BY m.id DESC
         LIMIT {limit}",
    )
    .bind("kind", kind)
    .bind("id", id)
    .bind("before", before)
    .bind("limit", limit)
    .query()?
    .select_as::<IdRow>()
    .await?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    let mut messages = Message::query()
        .filter(Message::id.is_in(rows.into_iter().map(|row| row.id).collect::<Vec<_>>()))
        .order_by(Message::id.desc())
        .get()
        .await?;

    Message::decrypt_all(&mut messages)?;

    Ok(messages)
}
