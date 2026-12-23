//! Keeping the application's [`MessageSearchEngine`] in step with the
//! messages in the database.
//!
//! [`MessageSearchEngine`]: crate::MessageSearchEngine

use std::collections::HashMap;
use std::time::{Duration, Instant};

use laravel::container::Inject;
use laravel::event::Event;
use laravel::queue::{Queueable, job};

use super::engine::{AnyEngine, MessageDocument, RegisteredEngine, registered};
use crate::events::{MessageEdited, MessageRemoved, MessageSent, MessageUnsent};
use crate::models::Message;

/// How often [`sync`] writes messages that change while it writes them
/// before it gives up and leaves them to the job's next try.
const MAX_WRITES: usize = 5;

/// The searchable ones among the messages with `ids`, as they are now.
async fn documents(ids: &[i64]) -> laravel::Result<HashMap<i64, MessageDocument>> {
    // From the primary: a replica may not have the change yet.
    let messages = Message::query()
        .use_write_connection()
        .filter(Message::id.is_in(ids.to_vec()))
        .get()
        .await?;

    Ok(messages
        .into_iter()
        .filter_map(MessageDocument::of)
        .map(|document| (document.id, document))
        .collect())
}

/// Makes `engine` match the database for the messages with `ids`: the
/// searchable ones are indexed, and the rest removed.
///
/// Two of these can handle one message at the same time, and the one that
/// read it first may write last. So after writing, this reads the messages
/// again and writes those that changed once more. Whoever writes last
/// therefore leaves what the database holds.
async fn sync(engine: &dyn AnyEngine, mut ids: Vec<i64>) -> laravel::Result<()> {
    let mut current = documents(&ids).await?;

    for _ in 0..MAX_WRITES {
        let found: Vec<MessageDocument> = ids
            .iter()
            .filter_map(|id| current.get(id))
            .cloned()
            .collect();
        let gone: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| !current.contains_key(id))
            .collect();

        if !found.is_empty() {
            engine.index(&found).await?;
        }
        if !gone.is_empty() {
            engine.remove(&gone).await?;
        }

        let latest = documents(&ids).await?;
        ids.retain(|id| latest.get(id) != current.get(id));
        if ids.is_empty() {
            return Ok(());
        }
        current = latest;
    }

    Err(laravel::abort_with(
        500,
        "Messages kept changing while they were being indexed.",
    ))
}

/// A queued job that makes the application's
/// [`MessageSearchEngine`](crate::MessageSearchEngine) match the database
/// for some messages: it indexes them, or removes the ones search leaves
/// out. The package queues it after every send, edit, unsend and removal.
/// Dispatch it yourself after changing messages with a query of your own.
///
/// It holds only ids and reads the messages when it runs, so message text
/// never sits in the jobs table, and it can run late, twice or out of order.
/// Does nothing without a registered engine.
#[derive(Debug, Queueable)]
pub struct IndexMessages {
    /// The messages to bring up to date, at most a few hundred.
    pub message_ids: Vec<i64>,
}

#[job(name = "musonza_chat.index_messages", tries = 5, backoff = [5.seconds(), 30.seconds(), 2.minutes()])]
impl IndexMessages {
    async fn handle(self) -> laravel::Result<()> {
        match registered().await? {
            Some(engine) if !self.message_ids.is_empty() => {
                sync(engine.as_ref(), self.message_ids).await
            }
            _ => Ok(()),
        }
    }
}

/// How long one [`IndexAllMessages`] job works before it leaves the rest to
/// another. Queue workers stop a job after 60 seconds by default.
const JOB_BUDGET: Duration = Duration::from_secs(20);

/// A queued job that brings every message in the application's
/// [`MessageSearchEngine`](crate::MessageSearchEngine) up to date, newest
/// first. Run it once after registering an engine, to add the messages from
/// before, and again to repair one that missed changes:
///
/// ```ignore
/// laravel::queue::dispatch(IndexAllMessages::default()).await?;
/// ```
///
/// After about 20 seconds it queues another job for the rest, so a large
/// table doesn't run into the worker's timeout. It never empties the engine
/// first, so searches keep working while it runs.
///
/// On a site already in use, set `CHAT_SEARCH_WITH_ENGINE=false` until it is
/// done: new messages go to the engine, and searches stay on the database.
#[derive(Debug, Queueable)]
pub struct IndexAllMessages {
    /// How many messages are read, and handed to the engine, at a time.
    /// 500 by default.
    pub batch_size: u64,
    /// Go on with the messages before this id. `None`, the default, starts
    /// at the newest; the job sets it when it queues the rest of its work.
    #[serde(default)]
    pub before_id: Option<i64>,
}

impl Default for IndexAllMessages {
    fn default() -> Self {
        Self {
            batch_size: 500,
            before_id: None,
        }
    }
}

impl IndexAllMessages {
    /// Reads this many messages at a time.
    pub fn batch_size(mut self, batch_size: u64) -> Self {
        self.batch_size = batch_size;
        self
    }
}

#[job(name = "musonza_chat.index_all_messages", tries = 5, backoff = [5.seconds(), 30.seconds(), 2.minutes()])]
impl IndexAllMessages {
    async fn handle(self) -> laravel::Result<()> {
        let Some(engine) = registered().await? else {
            return Ok(());
        };
        let started = Instant::now();
        let batch_size = self.batch_size.max(1);
        let mut before_id = self.before_id;

        loop {
            let mut batch = Message::query()
                .order_by(Message::id.desc())
                .limit(batch_size);
            if let Some(before_id) = before_id {
                batch = batch.filter(Message::id.lt(before_id));
            }
            let ids = batch.pluck(Message::id).await?;
            let count = ids.len() as u64;

            let Some(oldest) = ids.last().copied() else {
                return Ok(());
            };
            sync(engine.as_ref(), ids).await?;

            if count < batch_size {
                return Ok(());
            }
            before_id = Some(oldest);

            if started.elapsed() >= JOB_BUDGET {
                laravel::queue::dispatch(Self { before_id, ..self }).await?;
                return Ok(());
            }
        }
    }
}

/// Queues [`IndexMessages`] for messages that just changed, at most a few
/// hundred, when the application has an engine. The change is already saved,
/// so a failure is reported rather than returned, which would also skip other
/// listeners.
pub(crate) async fn changed(
    engine: &RegisteredEngine,
    message_ids: Vec<i64>,
) -> laravel::Result<()> {
    if engine.enabled()?.is_none() || message_ids.is_empty() {
        return Ok(());
    }

    if let Err(error) = laravel::queue::dispatch(IndexMessages { message_ids }).await {
        laravel::report(error);
    }

    Ok(())
}

pub(crate) async fn on_message_sent(
    event: Event<MessageSent>,
    engine: Inject<RegisteredEngine>,
) -> laravel::Result<()> {
    changed(&engine, vec![event.message_id]).await
}

pub(crate) async fn on_message_edited(
    event: Event<MessageEdited>,
    engine: Inject<RegisteredEngine>,
) -> laravel::Result<()> {
    changed(&engine, vec![event.message_id]).await
}

pub(crate) async fn on_message_unsent(
    event: Event<MessageUnsent>,
    engine: Inject<RegisteredEngine>,
) -> laravel::Result<()> {
    changed(&engine, vec![event.message_id]).await
}

pub(crate) async fn on_message_removed(
    event: Event<MessageRemoved>,
    engine: Inject<RegisteredEngine>,
) -> laravel::Result<()> {
    changed(&engine, vec![event.message_id]).await
}
