//! Taking someone's identity out of everything the package stores.

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, Values, values};

use crate::ParticipantRef;
use crate::broadcasting::dispatch_move;
use crate::events::ParticipantsLeft;
use crate::models::{Conversation, Participant, Presence, SavedFrom};
use crate::search::{RegisteredEngine, messages_changed};
use crate::tables::{self, prefixed};

/// The [`kind`](ParticipantRef::kind) of people who were
/// [anonymized](anonymize). Don't use it for participants of your own. To
/// show them under a name, register a resolver for it that returns, say,
/// `{ "name": "Deleted user" }` for every id; without one they have no
/// details.
pub const ANONYMIZED_KIND: &str = "anonymized";

/// How many people one pass over the tables looks for.
const PEOPLE: usize = 500;

/// How many rows are read, and then changed, at a time.
const ROWS: usize = 500;

/// Who each person becomes.
type Aliases = HashMap<ParticipantRef, ParticipantRef>;

/// Makes `people` anonymous everywhere in the package's tables, for good.
/// Each gets a random id of the kind [`ANONYMIZED_KIND`], the same one
/// everywhere, in place of their own: in their memberships, messages,
/// reactions, mentions, pins, flags, and the copies others saved to their
/// notes. The snapshot and the settings on their memberships, and when they
/// were last seen, are deleted.
///
/// Conversations keep their members and messages, so direct ones still work
/// for the other person. What people wrote stays as it is: message text and
/// `data`, files, conversation names, and the reasons given with flags.
///
/// The `chat:clean-up-participants --anonymize` command does this for members
/// the app can no longer find. Call it yourself when someone deletes their
/// account, once they can no longer use the chat. Unlike the command, that
/// also covers people who left all their conversations before.
///
/// Live updates stop reaching them, in direct conversations too, whatever
/// their client does: every conversation they are in moves to new channels
/// (see [`broadcasting`](crate::broadcasting)). Its members hear
/// [`ParticipantsLeft`] with nobody in `participants`, which tells them to
/// follow and doesn't repeat who it was. No other events are dispatched.
///
/// It reads the whole messages table once per 500 people, without locking it,
/// so in a large chat call it from a queued job. Rows change a few hundred at
/// a time, memberships last. When it fails partway, call it again: it changes
/// what is left, under another random id.
pub async fn anonymize(people: &[ParticipantRef]) -> laravel::Result<()> {
    let aliases: Aliases = people
        .iter()
        .filter(|who| who.kind != ANONYMIZED_KIND)
        .map(|who| {
            let alias = ParticipantRef::new(ANONYMIZED_KIND, laravel::str::uuid().to_string());
            (who.clone(), alias)
        })
        .collect();
    let people: Vec<&ParticipantRef> = aliases.keys().collect();

    for people in people.chunks(PEOPLE) {
        rename_senders(people, &aliases).await?;

        for table in [
            prefixed!("reactions"),
            prefixed!("message_deletions"),
            prefixed!("message_flags"),
            prefixed!("mentions"),
        ] {
            let columns = ("messageable_type", "messageable_id");
            rename(table, columns, people, &aliases).await?;
        }
        let columns = ("pinned_by_type", "pinned_by_id");
        rename(prefixed!("message_pins"), columns, people, &aliases).await?;

        Presence::query()
            .filter(Participant::of_any(people.iter().copied()))
            .delete()
            .await?;

        // Last, since these are what `chat:clean-up-participants` finds
        // people by when it has to run again.
        rename_members(people, &aliases).await?;
    }

    Ok(())
}

/// Rows whose `columns`, a kind and an id, name one of `people`.
fn names_any(columns: (&'static str, &'static str), people: &[&ParticipantRef]) -> db::Condition {
    let mut by_kind: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for who in people {
        by_kind.entry(&who.kind).or_default().push(who.id.as_str());
    }

    db::any(
        by_kind
            .into_iter()
            .map(|(kind, ids)| db::col(columns.0).eq(kind) & db::col(columns.1).is_in(ids)),
    )
}

#[derive(Debug, db::FromRow)]
struct NamedRow {
    id: i64,
    kind: String,
    who: String,
}

/// Replaces `people` in the two `columns` of `table`. It finds the rows first
/// and changes them by id, because most of these tables have no index that
/// leads with the person, and MySQL locks every row an update reads.
async fn rename(
    table: &'static str,
    columns: (&'static str, &'static str),
    people: &[&ParticipantRef],
    aliases: &Aliases,
) -> laravel::Result<()> {
    let mut after = 0;

    loop {
        let rows: Vec<NamedRow> = tables::table(table)
            .select((
                "id",
                db::col(columns.0).alias("kind"),
                db::col(columns.1).alias("who"),
            ))
            .filter(db::col("id").gt(after) & names_any(columns, people))
            .order_by("id")
            .limit(ROWS as u64)
            .get()
            .await?;
        let is_last = rows.len() < ROWS;
        after = rows.last().map_or(after, |row| row.id);

        let rows = rows
            .into_iter()
            .map(|row| (row.id, ParticipantRef::new(row.kind, row.who)));
        rename_rows(table, columns, rows, aliases).await?;

        if is_last {
            return Ok(());
        }
    }
}

/// Replaces who the given rows of `table`, by id, name in `columns`.
async fn rename_rows(
    table: &'static str,
    columns: (&'static str, &'static str),
    rows: impl IntoIterator<Item = (i64, ParticipantRef)>,
    aliases: &Aliases,
) -> laravel::Result<()> {
    let mut by_alias: HashMap<&ParticipantRef, Vec<i64>> = HashMap::new();
    for (id, who) in rows {
        if let Some(alias) = aliases.get(&who) {
            by_alias.entry(alias).or_default().push(id);
        }
    }

    for (alias, ids) in by_alias {
        tables::table(table)
            .filter(db::col("id").is_in(ids))
            .update(
                Values::new()
                    .set(columns.0, alias.kind.as_str())
                    .set(columns.1, alias.id.as_str()),
            )
            .await?;
    }

    Ok(())
}

#[derive(Debug, db::FromRow)]
struct SentRow {
    id: i64,
    sender_type: String,
    sender_id: String,
    saved_from: Option<SavedFrom>,
}

/// Replaces `people` as the senders of messages, and of the originals of
/// messages that others saved, in one pass over the table.
async fn rename_senders(people: &[&ParticipantRef], aliases: &Aliases) -> laravel::Result<()> {
    const SENDER: (&str, &str) = ("sender_type", "sender_id");
    let engine = laravel::resolve::<RegisteredEngine>().await?;
    let mut after = 0;

    loop {
        let rows: Vec<SentRow> = tables::table(prefixed!("messages"))
            .select(["id", "sender_type", "sender_id", "saved_from"])
            .filter(
                db::col("id").gt(after)
                    & (names_any(SENDER, people) | db::col("saved_from").is_not_null()),
            )
            .order_by("id")
            .limit(ROWS as u64)
            .get()
            .await?;
        let is_last = rows.len() < ROWS;
        after = rows.last().map_or(after, |row| row.id);

        let mut sent = Vec::new();
        for row in rows {
            if let Some(mut from) = row.saved_from
                && let Some(alias) = aliases.get(&from.sender())
            {
                from.sender_type = alias.kind.clone();
                from.sender_id = alias.id.to_string();
                tables::table(prefixed!("messages"))
                    .filter(db::col("id").eq(row.id))
                    .update(values! { saved_from: from })
                    .await?;
            }

            let sender = ParticipantRef::new(row.sender_type, row.sender_id);
            if aliases.contains_key(&sender) {
                sent.push((row.id, sender));
            }
        }

        // A search engine stores who sent a message.
        let ids = sent.iter().map(|(id, _)| *id).collect();
        rename_rows(prefixed!("messages"), SENDER, sent, aliases).await?;
        messages_changed(&engine, ids).await?;

        if is_last {
            return Ok(());
        }
    }
}

/// Replaces `people` as members, with the keys of their direct conversations.
async fn rename_members(people: &[&ParticipantRef], aliases: &Aliases) -> laravel::Result<()> {
    loop {
        // Those already renamed no longer match, so this is always the next page.
        let page = Participant::query()
            .filter(Participant::of_any(people.iter().copied()))
            .order_by(Participant::id)
            .limit(ROWS as u64)
            .get()
            .await?;
        if page.is_empty() {
            return Ok(());
        }

        // In the order of their ids, so two of these don't wait for each other.
        let ids: Vec<i64> = page.iter().map(|member| member.conversation_id).collect();
        let moved = tables::transaction(async |_| {
            // Nothing is sent to them until this is done, and what is sent
            // after goes to the new channels.
            let mut moved = Conversation::query()
                .filter(Conversation::id.is_in(ids))
                .order_by(Conversation::id)
                .lock_for_update()
                .get()
                .await?;
            for conversation in &mut moved {
                conversation.move_channels().await?;
            }

            rename_direct_keys(&page, aliases).await?;

            let mut by_alias: HashMap<&ParticipantRef, Vec<i64>> = HashMap::new();
            for member in &page {
                let alias = &aliases[&member.who()];
                by_alias.entry(alias).or_default().push(member.id);
            }
            for (alias, ids) in by_alias {
                Participant::query()
                    .filter(Participant::id.is_in(ids))
                    .update_values(values! {
                        messageable_type: alias.kind.as_str(),
                        messageable_id: alias.id.as_str(),
                        settings: None::<serde_json::Value>,
                        meta: None::<serde_json::Value>,
                        meta_refreshed_at: None::<laravel::time::Timestamp>,
                    })
                    .await?;
            }

            Ok(moved)
        })
        .await?;

        for conversation in moved {
            let told = dispatch_move(&[], |participants| ParticipantsLeft {
                conversation_id: conversation.id,
                participants,
                channel_version: conversation.channel_version,
                previous_channel_version: conversation.channel_version - 1,
            })
            .await;
            // A listener failed. The others still have to hear of theirs.
            if let Err(error) = told {
                laravel::report(error);
            }
        }
    }
}

/// A direct conversation's key names both people, so it changes with them.
async fn rename_direct_keys(members: &[Participant], aliases: &Aliases) -> laravel::Result<()> {
    let ids: Vec<i64> = members
        .iter()
        .map(|member| member.conversation_id)
        .collect();
    let direct = Conversation::query()
        .filter(Conversation::id.is_in(ids) & Conversation::direct_key.is_not_null())
        .pluck(Conversation::id)
        .await?;

    let mut pairs: HashMap<i64, Vec<ParticipantRef>> = HashMap::new();
    let both = Participant::query()
        .filter(Participant::conversation_id.is_in(direct))
        .get()
        .await?;
    for member in both {
        let who = member.who();
        let who = aliases.get(&who).cloned().unwrap_or(who);
        pairs.entry(member.conversation_id).or_default().push(who);
    }

    for (id, pair) in pairs {
        // A conversation with oneself has one member.
        let (Some(a), Some(b)) = (pair.first(), pair.last()) else {
            continue;
        };
        Conversation::query()
            .filter(Conversation::id.eq(id))
            .update_values(values! { direct_key: Conversation::direct_key_for(a, b) })
            .await?;
    }

    Ok(())
}
