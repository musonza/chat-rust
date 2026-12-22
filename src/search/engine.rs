//! Plugging in a search engine: what an application implements, how it
//! registers it, and how a search is answered through it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::container::{Container, Registrar};
use laravel::db::{self, Condition};
use laravel::time::Timestamp;

use crate::ParticipantRef;
use crate::models::{Message, Participant};
use crate::tables::{self, prefixed};

/// A search engine for messages, such as OpenSearch, Meilisearch or a
/// service of your own. Register one with
/// [`app.chat_search_engine(..)`](RegistersMessageSearchEngine::chat_search_engine)
/// and [`search_messages`](crate::search_messages) asks it instead of the
/// database:
///
/// ```ignore
/// struct OpenSearch { /* client */ }
///
/// impl MessageSearchEngine for OpenSearch {
///     async fn search(&self, query: &EngineQuery) -> laravel::Result<Vec<i64>> { /* .. */ }
///     async fn index(&self, messages: &[MessageDocument]) -> laravel::Result<()> { /* .. */ }
///     async fn remove(&self, ids: &[i64]) -> laravel::Result<()> { /* .. */ }
/// }
///
/// Application::configure().with_services(|app| {
///     app.chat_search_engine(OpenSearch::new());
/// })
/// ```
///
/// The engine only suggests message ids. The package loads those messages
/// from the database through the same access rules as its own search, so an
/// engine that is behind, or that ignores
/// [`conversations`](EngineQuery::conversations), can't show anyone a
/// message they may not see.
///
/// Messages reach the engine from the queued [`IndexMessages`](crate::IndexMessages)
/// job after each send, edit, unsend and removal. Run
/// [`IndexAllMessages`](crate::IndexAllMessages) once to add the messages
/// from before. Encrypted messages are never handed to an engine.
///
/// Give the engine's client a short timeout: a search waits for it before
/// it turns to the database.
pub trait MessageSearchEngine: Send + Sync + 'static {
    /// The ids of the messages that match `query`, newest (highest) first,
    /// at most [`limit`](EngineQuery::limit) of them. Return fewer only when
    /// there are no more: the package takes a short answer as the last one.
    fn search(&self, query: &EngineQuery)
    -> impl Future<Output = laravel::Result<Vec<i64>>> + Send;

    /// Adds `messages`, replacing any with the same id. The same message may
    /// come more than once.
    fn index(
        &self,
        messages: &[MessageDocument],
    ) -> impl Future<Output = laravel::Result<()>> + Send;

    /// Forgets the messages with these ids. Ids the engine doesn't hold
    /// aren't an error.
    fn remove(&self, ids: &[i64]) -> impl Future<Output = laravel::Result<()>> + Send;

    /// What a search does when [`search`](Self::search) fails, such as when
    /// the engine is down. [`OnSearchError::UseDatabase`] by default.
    fn on_error(&self) -> OnSearchError {
        OnSearchError::UseDatabase
    }

    /// Whether to use the engine at all, for one that is set up in some
    /// environments only. While it returns `false`, the package searches the
    /// database and hands the engine nothing. The application doesn't start
    /// when it returns an error, such as for settings that can't work.
    /// Enabled by default.
    fn is_enabled(&self) -> laravel::Result<bool> {
        Ok(true)
    }
}

/// What a search does when the engine fails. The error is reported either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OnSearchError {
    /// Search the database instead. Paging carries on, since both go by
    /// message id, but words may match differently.
    UseDatabase,
    /// Fail with [`ChatError::SearchUnavailable`](crate::ChatError::SearchUnavailable)
    /// (status 503), for a database that couldn't take the extra load.
    Refuse,
}

/// What a [`MessageSearchEngine`] is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineQuery {
    /// What to search for, never blank. How words match is up to the engine.
    pub terms: String,
    /// Who is searching.
    pub who: ParticipantRef,
    /// Where to search: every conversation `who` is in, or the one they
    /// asked for. Never empty.
    pub conversations: Vec<SearchScope>,
    /// Only messages with a lower id than this.
    pub before: Option<i64>,
    /// The most ids to return.
    pub limit: u64,
}

/// One conversation to search, and from where on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SearchScope {
    /// The conversation.
    pub conversation_id: i64,
    /// Only messages with a higher id than this, the point the person
    /// joined at or last cleared. `0` when they can see all of it. An
    /// engine may ignore it, since the package checks it too, at the cost
    /// of asking again for what it drops.
    pub after: i64,
}

/// A message as a [`MessageSearchEngine`] stores it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MessageDocument {
    /// The message's id, which is also its place in the order.
    pub id: i64,
    /// The conversation it is in.
    pub conversation_id: i64,
    /// Who sent it.
    pub sender: ParticipantRef,
    /// The message type, such as `text` or `image`.
    pub kind: String,
    /// The text to search.
    pub body: String,
    /// When it was sent.
    pub created_at: Timestamp,
}

impl MessageDocument {
    /// The document for `message` as stored, or `None` when search leaves
    /// it out: encrypted, unsent, removed, or without text.
    pub(super) fn of(message: Message) -> Option<Self> {
        if message.is_encrypted || message.is_unsent() || message.body.trim().is_empty() {
            return None;
        }

        Some(Self {
            id: message.id,
            conversation_id: message.conversation_id,
            sender: message.sender(),
            kind: message.kind,
            body: message.body,
            created_at: message.created_at,
        })
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = laravel::Result<T>> + Send + 'a>>;

/// [`MessageSearchEngine`] with boxed futures, so any engine fits one slot.
pub(crate) trait AnyEngine: Send + Sync + 'static {
    fn search<'a>(&'a self, query: &'a EngineQuery) -> BoxFuture<'a, Vec<i64>>;
    fn index<'a>(&'a self, messages: &'a [MessageDocument]) -> BoxFuture<'a, ()>;
    fn remove<'a>(&'a self, ids: &'a [i64]) -> BoxFuture<'a, ()>;
    fn on_error(&self) -> OnSearchError;
    fn is_enabled(&self) -> laravel::Result<bool>;
}

impl<E: MessageSearchEngine> AnyEngine for E {
    fn search<'a>(&'a self, query: &'a EngineQuery) -> BoxFuture<'a, Vec<i64>> {
        Box::pin(MessageSearchEngine::search(self, query))
    }

    fn index<'a>(&'a self, messages: &'a [MessageDocument]) -> BoxFuture<'a, ()> {
        Box::pin(MessageSearchEngine::index(self, messages))
    }

    fn remove<'a>(&'a self, ids: &'a [i64]) -> BoxFuture<'a, ()> {
        Box::pin(MessageSearchEngine::remove(self, ids))
    }

    fn on_error(&self) -> OnSearchError {
        MessageSearchEngine::on_error(self)
    }

    fn is_enabled(&self) -> laravel::Result<bool> {
        MessageSearchEngine::is_enabled(self)
    }
}

/// The application's engine, if it registered one.
#[derive(Default, Clone)]
pub(crate) struct RegisteredEngine {
    engine: Option<Arc<dyn AnyEngine>>,
}

impl RegisteredEngine {
    /// The engine, unless there is none or it isn't enabled.
    pub(crate) fn enabled(&self) -> laravel::Result<Option<Arc<dyn AnyEngine>>> {
        match &self.engine {
            Some(engine) if engine.is_enabled()? => Ok(Some(engine.clone())),
            _ => Ok(None),
        }
    }
}

/// The application's engine, if it registered one and that is enabled.
pub(super) async fn registered() -> laravel::Result<Option<Arc<dyn AnyEngine>>> {
    laravel::resolve::<RegisteredEngine>().await?.enabled()
}

/// Fails when the engine's settings can't work, for the application's boot.
pub(crate) async fn check_engine(app: &Container) -> laravel::Result<()> {
    app.resolve::<RegisteredEngine>().await?.enabled()?;

    Ok(())
}

/// Adds `app.chat_search_engine(..)` to the registrar.
pub trait RegistersMessageSearchEngine {
    /// Searches messages with `engine` and keeps it up to date, replacing
    /// any engine registered before.
    fn chat_search_engine(&mut self, engine: impl MessageSearchEngine);
}

impl RegistersMessageSearchEngine for Registrar {
    fn chat_search_engine(&mut self, engine: impl MessageSearchEngine) {
        self.builder::<RegisteredEngine>().engine = Some(Arc::new(engine));
    }
}

/// How many times one search asks the engine at most.
const MAX_ROUNDS: usize = 8;

/// The most ids one round asks for, unless the page itself is larger.
const MAX_ASK: u64 = 500;

/// Answers a search through `engine`: it suggests ids, and the messages
/// among them that pass `visible` fill the page. While messages are dropped
/// and the page isn't full, it asks for older ones, twice as many each time.
/// After [`MAX_ROUNDS`] the page stays short, so one search can't keep the
/// engine busy without end.
///
/// The inner error is the engine's; the outer one is the database's.
pub(super) async fn search(
    engine: &dyn AnyEngine,
    mut query: EngineQuery,
    visible: &Condition,
) -> laravel::Result<laravel::Result<Vec<Message>>> {
    let limit = query.limit;
    let mut page: Vec<Message> = Vec::new();

    if limit == 0 || query.conversations.is_empty() {
        return Ok(Ok(page));
    }

    for _ in 0..MAX_ROUNDS {
        let mut ids = match engine.search(&query).await {
            Ok(ids) => ids,
            Err(error) => return Ok(Err(error)),
        };
        let last_round = (ids.len() as u64) < query.limit;

        // Going back over the same messages would repeat them.
        ids.retain(|id| query.before.is_none_or(|before| *id < before));
        let Some(oldest) = ids.iter().copied().min() else {
            break;
        };

        page.extend(
            Message::query()
                .filter(Message::id.is_in(ids) & visible.clone())
                .order_by(Message::id.desc())
                .get()
                .await?,
        );

        if last_round || page.len() as u64 >= limit {
            break;
        }
        query.before = Some(oldest);
        query.limit = (query.limit.saturating_mul(2)).min(MAX_ASK.max(limit));
    }

    page.truncate(usize::try_from(limit).unwrap_or(usize::MAX));

    Ok(Ok(page))
}

#[derive(Debug, db::FromRow)]
struct ScopeRow {
    conversation_id: i64,
    cleared_through_message_id: Option<i64>,
}

/// Every conversation `who` is in, or only `conversation_id`.
pub(super) async fn scopes(
    who: &ParticipantRef,
    conversation_id: Option<i64>,
) -> laravel::Result<Vec<SearchScope>> {
    let mut memberships = tables::table(prefixed!("participants"))
        .select(["conversation_id", "cleared_through_message_id"])
        .filter(Participant::of(who));
    if let Some(conversation_id) = conversation_id {
        memberships = memberships.filter(Participant::conversation_id.eq(conversation_id));
    }
    let rows: Vec<ScopeRow> = memberships.get().await?;

    Ok(rows
        .into_iter()
        .map(|row| SearchScope {
            conversation_id: row.conversation_id,
            after: row.cleared_through_message_id.unwrap_or(0),
        })
        .collect())
}
