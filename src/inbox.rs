use std::collections::HashMap;

use laravel::db;
use serde::Serialize;

use crate::{Conversation, Messageable, Participant};

/// Which conversations [`inbox`] lists.
#[derive(Clone, Copy, Debug)]
pub struct InboxOptions {
    /// List archived conversations instead of active ones.
    pub archived: bool,
    /// How many conversations to list. Defaults to 25.
    pub limit: u64,
}

impl Default for InboxOptions {
    fn default() -> Self {
        Self {
            archived: false,
            limit: 25,
        }
    }
}

/// One row of a participant's inbox.
#[derive(Clone, Debug, Serialize)]
pub struct InboxEntry {
    /// The conversation.
    pub conversation: Conversation,
    /// The inbox owner's own membership, with their read position.
    pub participant: Participant,
    /// How many messages from others they haven't read.
    pub unread_count: i64,
    /// How many of the unread messages mention them.
    pub unread_mention_count: i64,
}

#[derive(Debug, db::FromRow)]
struct UnreadRow {
    conversation_id: i64,
    unread: i64,
}

/// `who`'s conversations, the ones they pinned first, then by most recent
/// activity, each with its unread and unread-mention counts. At most five
/// queries, however many conversations there are.
pub async fn inbox(
    who: &impl Messageable,
    options: InboxOptions,
) -> laravel::Result<Vec<InboxEntry>> {
    let archived = if options.archived {
        Participant::archived_at.is_not_null()
    } else {
        Participant::archived_at.is_null()
    };

    let memberships = Participant::query()
        .filter(Participant::of(who) & archived)
        .get()
        .await?;

    if memberships.is_empty() {
        return Ok(Vec::new());
    }

    // Pinned conversations come first, then the rest, each by latest activity.
    let (pinned, unpinned): (Vec<&Participant>, Vec<&Participant>) =
        memberships.iter().partition(|p| p.is_pinned());
    let mut conversations = Vec::new();

    for group in [pinned, unpinned] {
        let room = options.limit.saturating_sub(conversations.len() as u64);
        if group.is_empty() || room == 0 {
            continue;
        }

        let ids: Vec<i64> = group.iter().map(|p| p.conversation_id).collect();
        conversations.extend(
            Conversation::query()
                .filter(Conversation::id.is_in(ids))
                .order_by(Conversation::last_message_at.desc())
                .order_by(Conversation::id.desc())
                .limit(room)
                .get()
                .await?,
        );
    }

    let unread = unread_by_conversation(who, false).await?;
    let mentions = unread_by_conversation(who, true).await?;
    let mut memberships: HashMap<i64, Participant> = memberships
        .into_iter()
        .map(|p| (p.conversation_id, p))
        .collect();

    Ok(conversations
        .into_iter()
        .filter_map(|conversation| {
            let participant = memberships.remove(&conversation.id)?;
            let unread_count = unread.get(&conversation.id).copied().unwrap_or(0);
            let unread_mention_count = mentions.get(&conversation.id).copied().unwrap_or(0);

            Some(InboxEntry {
                conversation,
                participant,
                unread_count,
                unread_mention_count,
            })
        })
        .collect())
}

/// How many unread messages `who` has across all their conversations.
pub async fn total_unread(who: &impl Messageable) -> laravel::Result<i64> {
    Ok(unread_by_conversation(who, false).await?.values().sum())
}

/// Unread messages per conversation, or with `mentions_only` just the
/// unread messages that mention `who`.
async fn unread_by_conversation(
    who: &impl Messageable,
    mentions_only: bool,
) -> laravel::Result<HashMap<i64, i64>> {
    let who = who.participant_ref();
    let (kind, id) = (who.kind.as_str(), who.id.as_str());
    let mentions_only = i64::from(mentions_only);

    let rows = db::query!(
        "SELECT m.conversation_id AS conversation_id, COUNT(*) AS unread
         FROM chat_messages m
         JOIN chat_participants p ON p.conversation_id = m.conversation_id
         WHERE p.messageable_type = {kind}
           AND p.messageable_id = {id}
           AND m.id > COALESCE(p.last_read_message_id, 0)
           AND m.id > COALESCE(p.cleared_through_message_id, 0)
           AND m.unsent_at IS NULL
           AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
           AND m.id NOT IN (
             SELECT d.message_id FROM chat_message_deletions d
             WHERE d.messageable_type = {kind} AND d.messageable_id = {id}
           )
           AND ({mentions_only} = 0 OR m.id IN (
             SELECT x.message_id FROM chat_mentions x
             WHERE x.messageable_type = {kind} AND x.messageable_id = {id}
           ))
         GROUP BY m.conversation_id"
    )
    .select_as::<UnreadRow>()
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| (row.conversation_id, row.unread))
        .collect())
}
