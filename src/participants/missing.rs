//! Finding stored participants the app can no longer find, and
//! `chat:missing-participants`, which lists them. This only reads;
//! `clean_up.rs` has the command that changes something.

use std::collections::HashMap;

use laravel::console::{Console, clap};
use laravel::db;
use serde::Serialize;

use super::{ANONYMIZED_KIND, ParticipantResolver};
use crate::models::Participant;
use crate::tables::{self, prefixed};
use crate::{Bots, ParticipantId, ParticipantRef};

/// List members of conversations that their kind's resolver no longer finds
///
/// Asks each registered resolver about everyone who is a member of a
/// conversation, past any `cached(..)` wrapper, and lists the ones it leaves
/// out. Changes nothing. Exits with status 1 when a resolver failed, because
/// the list is then incomplete.
#[derive(clap::Parser)]
#[command(name = "chat:missing-participants")]
pub(crate) struct MissingParticipants {
    /// Check only participants of this kind, such as `user`
    #[arg(long)]
    kind: Option<String>,

    /// How many ids to send to a resolver at a time
    #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(1..=1_000))]
    batch_size: u64,

    /// Write the list to stdout as JSON
    #[arg(long)]
    json: bool,
}

/// A stored participant no resolver finds.
#[derive(Serialize)]
pub(super) struct Missing {
    pub(super) kind: String,
    pub(super) id: ParticipantId,
    /// How many conversations they are a member of.
    conversations: i64,
    /// The snapshot from the last conversation they joined.
    meta: Option<serde_json::Value>,
}

impl Missing {
    pub(super) fn who(&self) -> ParticipantRef {
        ParticipantRef::new(self.kind.as_str(), &self.id)
    }

    /// The name in their snapshot, safe to print to a terminal.
    fn name(&self) -> String {
        self.meta
            .as_ref()
            .and_then(|meta| meta["name"].as_str())
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .collect()
    }
}

#[laravel::console::command]
impl MissingParticipants {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let Found {
            missing,
            checked,
            failed,
        } = find(self.kind.as_deref(), self.batch_size, console).await?;

        if self.json {
            console.line(serde_json::to_string_pretty(&missing)?);
        } else if !missing.is_empty() {
            print_table(&missing, console);
        }
        console.info(format!(
            "Participants checked: {checked}. Not found: {}.",
            missing.len()
        ));

        Ok(u8::from(failed))
    }
}

/// Lists `missing` for a person to read.
pub(super) fn print_table(missing: &[Missing], console: &mut Console) {
    console.table(
        ["Kind", "Id", "Name", "Conversations"],
        missing.iter().map(|who| {
            [
                who.kind.clone(),
                who.id.to_string(),
                who.name(),
                who.conversations.to_string(),
            ]
        }),
    );
}

/// What [`find`] found.
pub(super) struct Found {
    pub(super) missing: Vec<Missing>,
    /// How many participants a resolver was asked about.
    pub(super) checked: usize,
    /// Whether a resolver failed, so that some weren't checked.
    pub(super) failed: bool,
}

/// Asks the resolvers about every member of a conversation, or those of one
/// `kind`, `batch_size` at a time. Tells `console` about kinds that couldn't
/// be checked.
pub(super) async fn find(
    kind: Option<&str>,
    batch_size: u64,
    console: &mut Console,
) -> laravel::Result<Found> {
    let kinds = super::kinds().await?;
    if kinds.is_empty() {
        return Err(laravel::abort_with(
            500,
            "No participant resolvers are registered, so there is nothing to check against. \
             Register them with `app.chat_participants().kind(..)`.",
        ));
    }
    let bots = laravel::resolve::<Bots>().await?;

    let stored = match kind {
        Some(kind) => vec![kind.to_owned()],
        None => stored_kinds().await?,
    };
    let mut missing = Vec::new();
    let mut checked = 0;
    let mut failed = false;

    for kind in stored {
        let resolver = kinds.resolver(&kind);
        let mut without_resolver = 0;
        let mut after = None;

        loop {
            let page = stored_ids(&kind, after.as_ref(), batch_size).await?;
            let is_last = (page.len() as u64) < batch_size;
            after = page.last().cloned();

            // Registered bots need no resolver.
            let ids: Vec<ParticipantId> = page
                .into_iter()
                .filter(|id| !bots.is_bot(&ParticipantRef::new(kind.as_str(), id)))
                .collect();

            match &resolver {
                None => without_resolver += ids.len(),
                Some(_) if ids.is_empty() => {}
                Some(resolver) => match not_found(resolver.as_ref(), &kind, &ids).await {
                    Ok(gone) => {
                        checked += ids.len();
                        missing.extend(describe(&kind, gone).await?);
                    }
                    Err(error) => {
                        // Whoever it was asked about may well exist, also
                        // for a kind that fails open.
                        laravel::report(error);
                        console.error(format!(
                            "The resolver for `{kind}` failed, so not all of its participants were checked."
                        ));
                        failed = true;
                        break;
                    }
                },
            }

            if is_last {
                break;
            }
        }

        if without_resolver > 0 {
            console.warn(format!(
                "Not checked: {without_resolver} of kind `{kind}`, which has no resolver."
            ));
        }
    }

    Ok(Found {
        missing,
        checked,
        failed,
    })
}

/// The ids among `ids` that exist no longer, as far as the resolver knows.
async fn not_found(
    resolver: &dyn ParticipantResolver,
    kind: &str,
    ids: &[ParticipantId],
) -> laravel::Result<Vec<ParticipantId>> {
    let found = resolver.resolve_uncached(kind, ids).await?;

    Ok(ids
        .iter()
        .filter(|id| !found.contains_key(*id))
        .cloned()
        .collect())
}

#[derive(Debug, db::FromRow)]
struct KindRow {
    messageable_type: String,
}

/// Every kind with a member in some conversation, without the one that stands
/// for people who were anonymized: nobody can find those.
async fn stored_kinds() -> laravel::Result<Vec<String>> {
    let rows: Vec<KindRow> = tables::table(prefixed!("participants"))
        .select(["messageable_type"])
        .distinct()
        .filter(db::col("messageable_type").ne(ANONYMIZED_KIND))
        .order_by("messageable_type")
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| row.messageable_type).collect())
}

#[derive(Debug, db::FromRow)]
struct IdRow {
    messageable_id: String,
}

/// The next `limit` ids of `kind` after `after`, each once. The database
/// orders them, by its own collation, so only it may compare them.
async fn stored_ids(
    kind: &str,
    after: Option<&ParticipantId>,
    limit: u64,
) -> laravel::Result<Vec<ParticipantId>> {
    let of_kind = db::col("messageable_type").eq(kind);
    let rest = match after {
        Some(after) => of_kind & db::col("messageable_id").gt(after.as_str()),
        None => of_kind,
    };

    let rows: Vec<IdRow> = tables::table(prefixed!("participants"))
        .select(["messageable_id"])
        .distinct()
        .filter(rest)
        .order_by("messageable_id")
        .limit(limit)
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|row| ParticipantId::from(row.messageable_id))
        .collect())
}

#[derive(Debug, db::FromRow)]
struct MembershipsRow {
    messageable_id: String,
    conversations: i64,
    latest: i64,
}

/// Adds what is stored about each of `ids`, keeping their order.
async fn describe(kind: &str, ids: Vec<ParticipantId>) -> laravel::Result<Vec<Missing>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let people: Vec<ParticipantRef> = ids.iter().map(|id| ParticipantRef::new(kind, id)).collect();
    let rows: Vec<MembershipsRow> = tables::table(prefixed!("participants"))
        .select((
            "messageable_id",
            db::raw!("count(*)").alias("conversations"),
            db::raw!("max(id)").alias("latest"),
        ))
        .filter(Participant::of_any(&people))
        .group_by(["messageable_id"])
        .get()
        .await?;

    let latest: Vec<i64> = rows.iter().map(|row| row.latest).collect();
    let mut meta: HashMap<i64, Option<serde_json::Value>> = Participant::query()
        .filter(Participant::id.is_in(latest))
        .get()
        .await?
        .into_iter()
        .map(|member| (member.id, member.meta))
        .collect();
    let mut rows: HashMap<String, MembershipsRow> = rows
        .into_iter()
        .map(|row| (row.messageable_id.clone(), row))
        .collect();

    // Someone without a row left every conversation in the meantime.
    Ok(ids
        .into_iter()
        .filter_map(|id| {
            let row = rows.remove(id.as_str())?;
            Some(Missing {
                kind: kind.to_owned(),
                id,
                conversations: row.conversations,
                meta: meta.remove(&row.latest).flatten(),
            })
        })
        .collect())
}
