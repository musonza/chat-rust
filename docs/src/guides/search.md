# Search

```rust
use musonza_chat::{MessageSearch, search_messages};

// Everything Alice can see, newest first
let hits = search_messages(&alice, MessageSearch::new("dinner friday").limit(20)).await?;
// The next page
let more = search_messages(&alice, MessageSearch::new("dinner friday").before(hits.last().unwrap().id)).await?;
// One conversation
let hits = conversation.search_messages(&alice, "dinner", MessagePage::latest(20)).await?;
```

Search leaves out what the searcher can't see in their timeline: conversations they're not in, messages from before they cleared a conversation, messages they deleted for themselves, and unsent messages. Results come newest first, and paging uses `before`, as with `messages_for`.

How terms match depends on the database:

| Database | Matching |
| --- | --- |
| PostgreSQL | Full-text search on a GIN index the migrations add, with web-search syntax: `"exact phrase"`, `or`, `-word`. Words are stemmed with `CHAT_SEARCH_LANGUAGE` (default `english`; use `simple` for no stemming, or another PostgreSQL text search configuration such as `german`) |
| MySQL / MariaDB | The `FULLTEXT` index the migrations add: messages that contain every word, ignoring case. That index leaves out common English words such as `the`, so they are ignored, and words of one or two letters, which are looked for in the messages themselves |
| SQLite | No full-text index: messages that contain every word, ignoring ASCII case. It reads every message the person can see, so it suits small apps, development and tests |

A search looks through the newest 2,000 messages first, in one conversation or across all of them. On PostgreSQL, when those hold less than a page of matches, a rare word is found through the index, and a common one (in 10,000 messages or more) by looking further back, up to 200,000 messages, before turning to the index. So both common and rare words are quick to find.

MySQL and MariaDB do the same, with two differences. A word is common when about 1 in 100 messages has it, going by 2,000 messages from all over the table. And a common word that the newest messages don't have is looked for in the person's own messages, from the newest back, unless going through the index should be faster. The slowest case is a word that is common elsewhere, but rare for someone who can see hundreds of thousands of messages: with 2 million messages in all, it took about a fifth of a second to a second for someone who can see 40,000 to 200,000, and up to about 2 seconds for someone who can see a million.

In messages over 4,000 bytes, MySQL and MariaDB may also find a common word inside a longer one, such as `art` in `start`.

On MySQL and MariaDB, the database's collation decides which letters count as the same. MariaDB before 11.5 usually defaults to `utf8mb4_general_ci`, where a search for one emoji finds them all; create the database with `utf8mb4_unicode_520_ci` to avoid that.

MySQL writes new messages to its index in batches, every few thousand messages. A search that uses the index at the moment it does so can find nothing, and the same search right after finds everything.

The PostgreSQL index is built with the `CHAT_SEARCH_LANGUAGE` set when the migration runs. If you change it later, rebuild the index in a migration of your own, or search falls back to reading every row:

```sql
drop index chat_messages_body_fulltext;
create index chat_messages_body_fulltext on chat_messages
    using gin ((to_tsvector('simple', coalesce(translate("body", '<>', '  '), ''))));
```

**Encrypted messages can't be searched.** With `CHAT_ENCRYPT_MESSAGES` on, bodies are ciphertext in the database, so search leaves those messages out. Messages stored before encryption was turned on stay searchable. They are never handed to a [search engine you plug in](#plugging-in-a-search-engine) either. If you need both, index the plain text yourself (for example from a `MessageSent` listener) and accept that the engine then holds it.

Over HTTP, the same search is `GET /messages/search?q=`, with optional `conversation_id`, `before` and `limit`.

## Plugging in a search engine

Database search needs no setup and suits most apps. Plug in a search engine when you want what the database lacks, such as typo tolerance, or when your app already runs one. Don't expect it to be faster: with 2 million messages on one machine, Meilisearch took 6 to 120 ms per search and PostgreSQL 11 to 69 ms.

Whichever engine you use:

- **It can't show anyone a message they may not see.** The engine only suggests message ids. The package loads those messages from the database, through the same access rules as its own search.
- **If it fails, the database answers.** The error is reported, and the search still returns results. An engine of your own can [refuse instead](#when-the-engine-is-down).
- **It holds a copy of your message text.** Secure and back it up as you do the database. Encrypted messages never reach it.
- **How words match is up to the engine**, so results can differ from the database's. They still come newest first and page with `before`.

### Meilisearch or Typesense

`LaravelSearch` searches messages with the framework's own `SEARCH_ENGINE`. Turn on the `laravel-search` feature:

```toml
musonza-chat = { version = "0.1", features = ["laravel-search"] }
```

Register the engine:

```rust
use musonza_chat::{LaravelSearch, RegistersMessageSearchEngine};

// src/app.rs
.with_services(|app| {
    app.chat_search_engine(LaravelSearch);
})
```

Then set the engine's variables:

| Engine | Variables |
| --- | --- |
| Meilisearch | `SEARCH_ENGINE=meilisearch`, `MEILISEARCH_HOST`, `MEILISEARCH_KEY` |
| Typesense | `SEARCH_ENGINE=typesense`, `TYPESENSE_HOST`, `TYPESENSE_PORT`, `TYPESENSE_PROTOCOL`, `TYPESENSE_API_KEY` |

Run the framework's `search:index` command on every deploy. It creates the `chat_messages` index (named after the table, so it follows [`CHAT_TABLE_PREFIX`](../reference/configuration.md#database)) with the settings that search needs. Then [add the messages you already have](#adding-the-messages-you-already-have).

Setting `SEARCH_ENGINE` for your own models doesn't send any messages there. Only registering `LaravelSearch` does. While `SEARCH_ENGINE` is `database`, the default, the package's own database search answers, so local development needs no server.

An engine registered with the framework's `app.search().extend(..)` works too if it can sort matches by `message_id`, newest first. Turbopuffer can't, so the app doesn't start with it.

### Any other engine

Implement `MessageSearchEngine` and register it the same way, with `app.chat_search_engine(..)`:

| Method | What it does |
| --- | --- |
| `search(&query)` | Returns the ids of matching messages, newest (highest) first, at most `query.limit` of them. Return fewer only when there are no more: a short answer is taken as the last one |
| `index(&messages)` | Stores messages, replacing any with the same id. The same message may come more than once |
| `remove(&ids)` | Forgets messages. An id the engine doesn't hold isn't an error |
| `on_error()` | Optional. What a search does when the engine fails |
| `is_enabled()` | Optional. Return `false` to use the database, for example where the engine isn't set up |

A query carries the `terms`, `who` is searching, the `conversations` they are in, `before` for paging, and the `limit`. Filter on `conversations`: results from elsewhere are dropped, and the package then has to ask again to fill the page. Each one also has an `after`, the message id the person can see from. An engine may ignore it, at the same cost.

Give the engine's client a short timeout, because a search waits for it before turning to the database.

For a complete engine, see the recipe [Searching with OpenSearch](../recipes/opensearch.md).

### Adding the messages you already have

New messages reach the engine by themselves. For the ones from before, dispatch `IndexAllMessages` once:

```rust
use musonza_chat::IndexAllMessages;

laravel::queue::dispatch(IndexAllMessages::default()).await?;
```

On a site already in use, switch over like this:

1. Deploy with `CHAT_SEARCH_WITH_ENGINE=false`. New messages go to the engine, and searches stay on the database.
2. Dispatch `IndexAllMessages` and wait until it is done. It works newest first, and queues another job for the rest every 20 seconds or so, so a large table doesn't run into the worker's timeout.
3. Remove the setting. Searches now use the engine. To go back, set it to `false` again.

### Keeping it up to date

After each send, edit, unsend and removal, a queued `IndexMessages` job updates the engine, so run a queue worker. Jobs hold message ids, not text, and read the messages when they run. They can run late, twice or out of order, and the engine still ends up with what the database holds.

If you change messages with a query of your own, dispatch `IndexMessages { message_ids }` for them. If the engine missed changes, for example after an outage outlasted the job's retries, run `IndexAllMessages` again. It never empties the engine first, so searches keep working while it runs.

### When the engine is down

By default the database answers. If your database couldn't take that extra load, refuse the search instead:

```rust
fn on_error(&self) -> OnSearchError {
    OnSearchError::Refuse
}
```

The search then fails with `ChatError::SearchUnavailable`, a 503 from the routes.
