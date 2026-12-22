//! A ready-made engine on top of `laravel::search`, the framework's own
//! search layer. Behind the `laravel-search` feature.

use laravel::config::search::{EngineConfig, Search as SearchConfig};
use laravel::db;
use laravel::model::model;
use laravel::search::{self, Searchable};
use laravel::time::Timestamp;
use serde_json::json;

use super::engine::{EngineQuery, MessageDocument, MessageSearchEngine, SearchScope};
use crate::tables::with_table_name;

/// Searches messages with the application's `SEARCH_ENGINE`: Meilisearch,
/// Typesense, or an engine registered with `app.search().extend(..)` that
/// can return matches newest first. Needs the `laravel-search` feature.
///
/// ```ignore
/// Application::configure().with_services(|app| {
///     app.chat_search_engine(LaravelSearch);
/// })
/// ```
///
/// Registering it is what sends messages to the engine: setting
/// `SEARCH_ENGINE` for the app's own models doesn't.
///
/// Run `search:index` on deploy, as for any searchable model, to create the
/// `chat_messages` index with its settings. Then add the messages from before
/// with [`IndexAllMessages`](crate::IndexAllMessages), or with
/// `search:import chat_messages`.
///
/// Every word has to match, as in the package's own search. While
/// `SEARCH_ENGINE` is `database`, as it is when unset, the package's own
/// database search answers. Turbopuffer ranks matches by relevance only, so
/// the application doesn't start with it.
#[derive(Clone, Copy, Debug, Default)]
pub struct LaravelSearch;

/// The most ids asked for at once. Meilisearch returns 1,000 at most.
const MAX_ASK: u64 = 500;

/// The most characters of conversation ids in one Typesense search. The
/// framework sends it as a URL, whose query Typesense caps at 4,000
/// characters, and the words and the rest of the filter need room too.
const MAX_TYPESENSE_LIST: usize = 2_000;

macro_rules! searchable_message {
    ($table:tt) => {
        /// The columns of `chat_messages` that search needs. This is a model of its
        /// own because the framework sends every write through a searchable model to
        /// `SEARCH_ENGINE`. Nothing is written through this one, so messages go
        /// there only when [`LaravelSearch`] syncs them.
        #[model(table = $table, searchable(document = SearchDocument))]
        pub struct SearchableMessage {
            pub id: i64,
            pub conversation_id: i64,
            pub body: String,
            pub is_encrypted: bool,
            pub unsent_at: Option<Timestamp>,
        }
    };
}
with_table_name!("messages", searchable_message);

/// What the engine stores. `message_id` repeats the id as a number, since
/// Typesense keeps keys as text and can't order by them.
#[derive(search::Document)]
pub struct SearchDocument {
    #[search(filterable, sortable)]
    message_id: i64,
    #[search(filterable)]
    conversation_id: i64,
    #[search(full_text)]
    body: String,
}

impl From<&SearchableMessage> for SearchDocument {
    fn from(message: &SearchableMessage) -> Self {
        Self {
            message_id: message.id,
            conversation_id: message.conversation_id,
            body: message.body.clone(),
        }
    }
}

impl Searchable for SearchableMessage {
    /// The same messages as [`MessageDocument::of`] keeps.
    fn indexed(query: db::Builder<Self>) -> db::Builder<Self> {
        query.filter(Self::is_encrypted.eq(false) & Self::unsent_at.is_null() & Self::body.ne(""))
    }
}

/// Syncs the messages with `ids`: the framework reads each one, and indexes
/// it or, if `indexed` leaves it out, removes it. An id whose row is gone
/// stays in the engine, where it does no harm: a search loads the rows.
async fn sync(ids: Vec<i64>) -> laravel::Result<()> {
    search::sync(SearchableMessage::query().filter(SearchableMessage::id.is_in(ids))).await
}

/// The application's `SEARCH_ENGINE`.
fn configured() -> EngineConfig {
    laravel::config().section::<SearchConfig>().engine.clone()
}

/// `conversations` in as few groups as the engine can take, one search each.
fn groups(conversations: &[SearchScope]) -> Vec<&[SearchScope]> {
    if !matches!(configured(), EngineConfig::Typesense(_)) {
        return vec![conversations];
    }

    let mut groups = Vec::new();
    let (mut start, mut length) = (0, 0);
    for (index, scope) in conversations.iter().enumerate() {
        // The id and its comma, which the URL writes as `%2C`.
        let added = scope.conversation_id.to_string().len() + 3;
        if length + added > MAX_TYPESENSE_LIST && index > start {
            groups.push(&conversations[start..index]);
            (start, length) = (index, 0);
        }
        length += added;
    }
    groups.push(&conversations[start..]);

    groups
}

/// The ids of the newest matches in `conversations`, newest first, at most
/// the query's limit.
async fn newest_in(
    conversations: &[SearchScope],
    query: &EngineQuery,
) -> laravel::Result<Vec<i64>> {
    let mut search =
        SearchableMessage::search(query.terms.as_str()).order_by(db::col("message_id").desc());

    // Both engines otherwise settle for messages with some of the words, and
    // newest first, those would come before better matches.
    search = match configured() {
        EngineConfig::Meilisearch(_) => search.options(json!({ "matchingStrategy": "all" })),
        EngineConfig::Typesense(_) => search.options(json!({ "drop_tokens_threshold": 0 })),
        _ => search,
    };

    search = match conversations {
        [only] => search
            .filter(SearchableMessage::conversation_id.eq(only.conversation_id))
            .filter(db::col("message_id").gt(only.after)),
        // Each has its own `after`, which one filter can't say.
        many => {
            let ids: Vec<i64> = many.iter().map(|scope| scope.conversation_id).collect();
            search.filter(SearchableMessage::conversation_id.is_in(ids))
        }
    };

    let mut found: Vec<i64> = Vec::new();
    let mut before = query.before;
    loop {
        let ask = (query.limit - found.len() as u64).min(MAX_ASK);
        let mut page = search.clone().limit(ask);
        if let Some(before) = before {
            page = page.filter(db::col("message_id").lt(before));
        }
        let ids = page.keys().await?;
        let last = (ids.len() as u64) < ask;
        found.extend(ids);

        if last || found.len() as u64 >= query.limit {
            return Ok(found);
        }
        before = found.last().copied();
    }
}

impl MessageSearchEngine for LaravelSearch {
    async fn search(&self, query: &EngineQuery) -> laravel::Result<Vec<i64>> {
        // The newest matches of all conversations are among the newest of
        // each group.
        let mut found = Vec::new();
        for group in groups(&query.conversations) {
            found.extend(newest_in(group, query).await?);
        }
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.truncate(usize::try_from(query.limit).unwrap_or(usize::MAX));

        Ok(found)
    }

    async fn index(&self, messages: &[MessageDocument]) -> laravel::Result<()> {
        sync(messages.iter().map(|message| message.id).collect()).await
    }

    async fn remove(&self, ids: &[i64]) -> laravel::Result<()> {
        sync(ids.to_vec()).await
    }

    fn is_enabled(&self) -> laravel::Result<bool> {
        match configured() {
            EngineConfig::Database => Ok(false),
            EngineConfig::Turbopuffer(_) => Err(laravel::abort_with(
                500,
                "`LaravelSearch` can't search messages with Turbopuffer, which can't return \
                 matches newest first. Use Meilisearch or Typesense, or register a \
                 `MessageSearchEngine` of your own.",
            )),
            _ => Ok(true),
        }
    }
}
