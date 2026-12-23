use std::collections::HashMap;

use laravel::db::{self, Condition, Driver};
use serde::Serialize;

use crate::tables::{self, Sql, prefixed};
use crate::{Conversation, ConversationCursor, Messageable, Participant};

/// Which conversations [`inbox`] lists.
#[derive(Clone, Copy, Debug)]
pub struct InboxOptions {
    /// List archived conversations instead of active ones.
    pub archived: bool,
    /// How many conversations to list. Defaults to 25.
    pub limit: u64,
    /// List the conversations after this place, for the next page: the
    /// [`cursor`](InboxEntry::cursor) of the last entry of the page before.
    /// `None` starts at the top.
    pub before: Option<ConversationCursor>,
}

impl Default for InboxOptions {
    fn default() -> Self {
        Self {
            archived: false,
            limit: 25,
            before: None,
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
    /// How many messages from others they haven't read, up to
    /// [`MAX_UNREAD_COUNT`].
    pub unread_count: i64,
    /// How many of the unread messages mention them, up to
    /// [`MAX_UNREAD_COUNT`].
    pub unread_mention_count: i64,
}

impl InboxEntry {
    /// The place in the inbox just after this entry, for
    /// [`InboxOptions::before`].
    pub fn cursor(&self) -> ConversationCursor {
        ConversationCursor {
            pinned: self.participant.is_pinned(),
            ..self.conversation.cursor()
        }
    }
}

/// Where counting unread messages stops, in each conversation. A count of
/// this many means "this many or more", which clients can show as "99+".
/// Without a limit, someone who left a busy group unread would wait for the
/// whole backlog to be counted each time they open their inbox.
pub const MAX_UNREAD_COUNT: u64 = 100;

#[derive(Debug, db::FromRow)]
struct UnreadRow {
    conversation_id: i64,
    unread: i64,
    mentions: i64,
}

/// `who`'s conversations, the ones they pinned first, then by most recent
/// activity, each with its unread and unread-mention counts, which stop at
/// [`MAX_UNREAD_COUNT`]. A handful of queries, however many conversations
/// there are.
pub async fn inbox(
    who: &impl Messageable,
    options: InboxOptions,
) -> laravel::Result<Vec<InboxEntry>> {
    let who = who.participant_ref();
    let mut conversations = Vec::new();

    // Pinned conversations come first, then the rest, each by latest activity.
    for pinned in [true, false] {
        let room = options.limit.saturating_sub(conversations.len() as u64);
        let after = options.before.filter(|cursor| cursor.pinned == pinned);
        let done = options
            .before
            .is_some_and(|cursor| pinned && !cursor.pinned);
        if room == 0 || done {
            continue;
        }

        let mine = tables::table(prefixed!("participants"))
            .select(["conversation_id"])
            .filter(
                db::col("messageable_type").eq(who.kind.as_str())
                    & db::col("messageable_id").eq(who.id.as_str())
                    & is_set("archived_at", options.archived)
                    & is_set("pinned_at", pinned),
            );
        let mut listed = Conversation::id.is_in(mine);
        if let Some(cursor) = after {
            listed &= cursor.rest()?;
        }

        conversations.extend(
            Conversation::query()
                .filter(listed)
                .order_by(Conversation::last_message_at.desc())
                .order_by(Conversation::id.desc())
                .limit(room)
                .get()
                .await?,
        );
    }

    if conversations.is_empty() {
        return Ok(Vec::new());
    }

    let ids: Vec<i64> = conversations.iter().map(|c| c.id).collect();
    let memberships = Participant::query()
        .filter(Participant::conversation_id.is_in(ids) & Participant::of(&who))
        .get()
        .await?;
    let listed = memberships.iter().map(|p| p.id).collect();
    let mut unread = unread_counts(&who, listed).await?;
    let mut memberships: HashMap<i64, Participant> = memberships
        .into_iter()
        .map(|p| (p.conversation_id, p))
        .collect();

    Ok(conversations
        .into_iter()
        .filter_map(|conversation| {
            let participant = memberships.remove(&conversation.id)?;
            let (unread_count, unread_mention_count) =
                unread.remove(&conversation.id).unwrap_or_default();

            Some(InboxEntry {
                conversation,
                participant,
                unread_count,
                unread_mention_count,
            })
        })
        .collect())
}

fn is_set(column: &'static str, set: bool) -> Condition {
    if set {
        db::col(column).is_not_null()
    } else {
        db::col(column).is_null()
    }
}

/// How many unread messages `who` has across all their conversations. Each
/// conversation adds at most [`MAX_UNREAD_COUNT`].
pub async fn total_unread(who: &impl Messageable) -> laravel::Result<i64> {
    let memberships: Vec<i64> = Participant::query()
        .filter(Participant::of(who))
        .pluck(Participant::id)
        .await?;
    let mut total = 0;

    for chunk in memberships.chunks(1_000) {
        let counts = unread_counts(who, chunk.to_vec()).await?;
        total += counts.values().map(|(unread, _)| unread).sum::<i64>();
    }

    Ok(total)
}

/// Unread messages, and how many of them mention `who`, for the memberships
/// with these ids, keyed by conversation.
///
/// Each count first looks for the row at the limit, and counts only when
/// there isn't one, so a long backlog isn't read to its end. That first
/// look has no ORDER BY on purpose: the order doesn't change whether the row
/// exists, and asking for one can make Postgres read and sort the whole
/// backlog. For the same reason the messages `who` deleted are a plain
/// `NOT IN` list, looked up once. (Counting a limited subquery would be
/// shorter, but MariaDB doesn't let one refer to the outer query.)
async fn unread_counts(
    who: &impl Messageable,
    memberships: Vec<i64>,
) -> laravel::Result<HashMap<i64, (i64, i64)>> {
    if memberships.is_empty() {
        return Ok(HashMap::new());
    }

    // The queries say 100 where they reach the limit.
    const { assert!(MAX_UNREAD_COUNT == 100) };
    let last = MAX_UNREAD_COUNT as i64 - 1;
    let who = who.participant_ref();
    let (kind, id) = (who.kind.as_str(), who.id.as_str());

    if let Driver::MySql | Driver::MariaDb = tables::connection()?.driver() {
        return unread_counts_mysql(kind, id, memberships).await;
    }

    let rows = Sql::new(
        "SELECT p.conversation_id AS conversation_id,
                COALESCE(
                  (SELECT 100 FROM chat_messages m
                    WHERE m.conversation_id = p.conversation_id
                      AND m.id > COALESCE(p.last_read_message_id, 0)
                      AND m.id > COALESCE(p.cleared_through_message_id, 0)
                      AND m.unsent_at IS NULL
                      AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
                      AND m.id NOT IN (
                        SELECT d.message_id FROM chat_message_deletions d
                        WHERE d.messageable_type = {kind} AND d.messageable_id = {id})
                    LIMIT 1 OFFSET {last}),
                  (SELECT COUNT(*) FROM chat_messages m
                    WHERE m.conversation_id = p.conversation_id
                      AND m.id > COALESCE(p.last_read_message_id, 0)
                      AND m.id > COALESCE(p.cleared_through_message_id, 0)
                      AND m.unsent_at IS NULL
                      AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
                      AND m.id NOT IN (
                        SELECT d.message_id FROM chat_message_deletions d
                        WHERE d.messageable_type = {kind} AND d.messageable_id = {id}))
                ) AS unread,
                COALESCE(
                  (SELECT 100 FROM chat_mentions x JOIN chat_messages m ON m.id = x.message_id
                    WHERE m.conversation_id = p.conversation_id
                      AND m.id > COALESCE(p.last_read_message_id, 0)
                      AND m.id > COALESCE(p.cleared_through_message_id, 0)
                      AND m.unsent_at IS NULL
                      AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
                      AND x.messageable_type = {kind} AND x.messageable_id = {id}
                      AND x.conversation_id = p.conversation_id
                      AND x.message_id > COALESCE(p.last_read_message_id, 0)
                      AND m.id NOT IN (
                        SELECT d.message_id FROM chat_message_deletions d
                        WHERE d.messageable_type = {kind} AND d.messageable_id = {id})
                    LIMIT 1 OFFSET {last}),
                  (SELECT COUNT(*) FROM chat_mentions x JOIN chat_messages m ON m.id = x.message_id
                    WHERE m.conversation_id = p.conversation_id
                      AND m.id > COALESCE(p.last_read_message_id, 0)
                      AND m.id > COALESCE(p.cleared_through_message_id, 0)
                      AND m.unsent_at IS NULL
                      AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
                      AND x.messageable_type = {kind} AND x.messageable_id = {id}
                      AND x.conversation_id = p.conversation_id
                      AND x.message_id > COALESCE(p.last_read_message_id, 0)
                      AND m.id NOT IN (
                        SELECT d.message_id FROM chat_message_deletions d
                        WHERE d.messageable_type = {kind} AND d.messageable_id = {id}))
                ) AS mentions
         FROM chat_participants p
         WHERE p.id IN ({...memberships})",
    )
    .bind("kind", kind)
    .bind("id", id)
    .bind("last", last)
    .bind_list("memberships", memberships)
    .query()?
    .select_as::<UnreadRow>()
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| (row.conversation_id, (row.unread, row.mentions)))
        .collect())
}

#[derive(Debug, db::FromRow)]
struct BehindRow {
    conversation_id: i64,
    seen: i64,
}

/// How many conversations one query counts on MySQL.
const COUNTED_AT_ONCE: usize = 25;

/// [`unread_counts`] on MySQL and MariaDB, which use an index range only for
/// a bound they know beforehand. With each membership's read position taken
/// from the outer query, they read every conversation from its first message.
/// So this looks the positions up first, and then counts each conversation
/// with its own as a plain value. Conversations read to the end, usually
/// most of them, are left out of the second step, and of the result.
async fn unread_counts_mysql(
    kind: &str,
    id: &str,
    memberships: Vec<i64>,
) -> laravel::Result<HashMap<i64, (i64, i64)>> {
    let behind = Sql::new(
        "SELECT * FROM (
            SELECT p.conversation_id AS conversation_id,
                   GREATEST(COALESCE(p.last_read_message_id, 0),
                            COALESCE(p.cleared_through_message_id, 0)) AS seen,
                   (SELECT m.id FROM chat_messages m
                    WHERE m.conversation_id = p.conversation_id
                    ORDER BY m.conversation_id DESC, m.id DESC
                    LIMIT 1) AS newest
            FROM chat_participants p
            WHERE p.id IN ({...memberships})) positions
         WHERE newest > seen",
    )
    .bind_list("memberships", memberships)
    .query()?
    .select_as::<BehindRow>()
    .await?;

    let mut counts = HashMap::with_capacity(behind.len());
    for chunk in behind.chunks(COUNTED_AT_ONCE) {
        let selects = chunk.iter().map(|row| {
            Sql::new(
                "SELECT CAST({conversation} AS SIGNED) AS conversation_id,
                        (SELECT COUNT(*) FROM (
                            SELECT 1 FROM chat_messages m
                            WHERE m.conversation_id = {conversation}
                              AND m.id > {seen}
                              AND m.unsent_at IS NULL
                              AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
                              AND m.id NOT IN (
                                SELECT d.message_id FROM chat_message_deletions d
                                WHERE d.messageable_type = {kind} AND d.messageable_id = {id})
                            LIMIT 100) counted) AS unread,
                        (SELECT COUNT(*) FROM (
                            SELECT 1 FROM chat_mentions x JOIN chat_messages m ON m.id = x.message_id
                            WHERE x.messageable_type = {kind} AND x.messageable_id = {id}
                              AND x.conversation_id = {conversation}
                              AND x.message_id > {seen}
                              AND m.conversation_id = {conversation}
                              AND m.unsent_at IS NULL
                              AND NOT (m.sender_type = {kind} AND m.sender_id = {id})
                              AND m.id NOT IN (
                                SELECT d.message_id FROM chat_message_deletions d
                                WHERE d.messageable_type = {kind} AND d.messageable_id = {id})
                            LIMIT 100) counted) AS mentions",
            )
            .bind("conversation", row.conversation_id)
            .bind("seen", row.seen)
            .bind("kind", kind)
            .bind("id", id)
        });
        let rows = Sql::union_all(selects)?.select_as::<UnreadRow>().await?;
        counts.extend(
            rows.into_iter()
                .map(|row| (row.conversation_id, (row.unread, row.mentions))),
        );
    }

    Ok(counts)
}
