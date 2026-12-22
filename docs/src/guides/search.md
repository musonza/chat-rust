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
| MySQL / MariaDB | The `FULLTEXT` index the migrations add, in natural language mode |
| SQLite | No full-text index: messages that contain every word, ignoring ASCII case. It reads every message the person can see, so it suits small apps, development and tests |

On PostgreSQL, a search looks through the newest 2,000 messages first, in one conversation or across all of them. When those hold less than a page of matches, a rare word is found through the index, and a common one (in 10,000 messages or more) by looking further back, up to 200,000 messages, before turning to the index. So both common and rare words are quick to find.

The PostgreSQL index is built with the `CHAT_SEARCH_LANGUAGE` set when the migration runs. If you change it later, rebuild the index in a migration of your own, or search falls back to reading every row:

```sql
drop index chat_messages_body_fulltext;
create index chat_messages_body_fulltext on chat_messages
    using gin ((to_tsvector('simple', coalesce(translate("body", '<>', '  '), ''))));
```

**Encrypted messages can't be searched.** With `CHAT_ENCRYPT_MESSAGES` on, bodies are ciphertext in the database, so search leaves those messages out. Messages stored before encryption was turned on stay searchable. If you need both, index the plain text in a search engine of your own (for example from a `MessageSent` listener) and accept that the engine then holds it.

Over HTTP, the same search is `GET /messages/search?q=`, with optional `conversation_id`, `before` and `limit`.
