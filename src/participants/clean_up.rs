//! `chat:clean-up-participants`, which removes participants the app can no
//! longer find from their groups, or makes them anonymous.

use std::collections::{BTreeMap, HashSet};

use laravel::console::{Console, clap};

use super::missing::{self, Found, Missing};
use crate::ParticipantRef;
use crate::models::{Conversation, Participant};

/// Remove or anonymize members that their kind's resolver no longer finds
///
/// Finds the same people as `chat:missing-participants`, shows them and asks
/// before it changes anything. Exits with status 1 when it was told not to go
/// on, or when a resolver failed: whoever that one was asked about is left
/// alone, and the others are still cleaned up.
#[derive(clap::Parser)]
#[command(name = "chat:clean-up-participants")]
#[command(group(clap::ArgGroup::new("action").required(true).args(["remove", "anonymize"])))]
pub(crate) struct CleanUpParticipants {
    /// Remove them from their groups. Their messages stay, under their id, and
    /// so do their direct conversations
    #[arg(long)]
    remove: bool,

    /// Replace them everywhere, messages included, with a random id that says
    /// nothing about them. This can't be undone
    #[arg(long, alias = "anonymise")]
    anonymize: bool,

    /// Clean up only participants of this kind, such as `user`
    #[arg(long)]
    kind: Option<String>,

    /// Change nothing when there are more people than this to clean up. That
    /// many can also mean that a resolver is wrong
    #[arg(long, default_value_t = 100)]
    max: usize,

    /// How many ids to send to a resolver at a time
    #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u64).range(1..=1_000))]
    batch_size: u64,

    /// Don't ask first
    #[arg(long)]
    force: bool,
}

#[laravel::console::command]
impl CleanUpParticipants {
    async fn handle(self, console: &mut Console) -> laravel::Result<u8> {
        let Found {
            mut missing,
            checked,
            failed,
        } = missing::find(self.kind.as_deref(), self.batch_size, console).await?;
        console.info(format!(
            "Participants checked: {checked}. Not found: {}.",
            missing.len()
        ));

        let mut groups = Vec::new();
        if self.remove {
            groups = groups_of(&missing).await?;
            let in_groups: HashSet<&ParticipantRef> =
                groups.iter().flat_map(|(_, people)| people).collect();
            let found = missing.len();
            missing.retain(|who| in_groups.contains(&who.who()));

            if missing.len() < found {
                console.info(format!(
                    "Only in direct conversations, which keep both people: {}. \
                     Use --anonymize for those.",
                    found - missing.len()
                ));
            }
        }

        let count = missing.len();
        if count == 0 {
            console.info("Nobody to clean up.");
            return Ok(u8::from(failed));
        }
        missing::print_table(&missing, console);

        if count > self.max {
            console.error(format!(
                "{count} is more than --max {}, so nothing was changed. If the list is right, \
                 run this again with --max {count}.",
                self.max
            ));
            return Ok(1);
        }

        let question = if self.remove {
            format!("Remove {count} from their groups?")
        } else {
            format!("Anonymize {count} for good?")
        };
        if !self.force && !console.confirm(question).default(false).await? {
            console.warn("Nothing was changed.");
            return Ok(1);
        }

        if self.remove {
            for (group, people) in &groups {
                group.remove_participants(people).await?;
            }
            console.info(format!("Removed from their groups: {count}."));
        } else {
            let people: Vec<ParticipantRef> = missing.iter().map(Missing::who).collect();
            super::anonymize(&people).await?;
            console.info(format!("Anonymized: {count}."));
        }

        Ok(u8::from(failed))
    }
}

/// The groups that any of `missing` are in, each with those of them in it.
async fn groups_of(
    missing: &[Missing],
) -> laravel::Result<Vec<(Conversation, Vec<ParticipantRef>)>> {
    let people: Vec<ParticipantRef> = missing.iter().map(Missing::who).collect();
    let mut members: BTreeMap<i64, Vec<ParticipantRef>> = BTreeMap::new();
    for people in people.chunks(500) {
        let memberships = Participant::query()
            .filter(Participant::of_any(people))
            .get()
            .await?;
        for member in memberships {
            members
                .entry(member.conversation_id)
                .or_default()
                .push(member.who());
        }
    }

    let mut groups = Vec::new();
    let ids: Vec<i64> = members.keys().copied().collect();
    for ids in ids.chunks(500) {
        let found = Conversation::query()
            .filter(Conversation::id.is_in(ids.to_vec()) & Conversation::direct_key.is_null())
            .order_by(Conversation::id)
            .get()
            .await?;
        groups.extend(found.into_iter().filter_map(|group| {
            let people = members.remove(&group.id)?;
            Some((group, people))
        }));
    }

    Ok(groups)
}
