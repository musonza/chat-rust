# Searching with OpenSearch

The package searches messages in your database, and can use Meilisearch or Typesense with [no code](../guides/search.md#meilisearch-or-typesense). For anything else, implement `MessageSearchEngine`. This is a complete engine for OpenSearch, using the framework's HTTP client. It should need little change for Elasticsearch, whose API is close.

```rust
use laravel::http::client::Client;
use laravel::time::ToSpan;
use musonza_chat::{EngineQuery, MessageDocument, MessageSearchEngine};
use serde_json::{Value, json};

pub struct OpenSearch {
    client: Client,
    url: String, // such as http://localhost:9200/chat_messages
}

impl OpenSearch {
    pub fn new(url: impl Into<String>) -> Self {
        // A search waits for the engine before it turns to the database.
        let client = Client::new().timeout(2.seconds());

        Self { client, url: url.into() }
    }

    /// Sends one bulk request, a JSON value per line.
    async fn bulk(&self, lines: Vec<Value>) -> laravel::Result<()> {
        let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let result: Value = self.client
            .post(format!("{}/_bulk", self.url))
            .body(body, "application/x-ndjson")
            .ensure_successful()
            .await?
            .json()?;

        // OpenSearch answers 200 even when it refused some of the messages.
        // An error makes the queue try the job again.
        if result["errors"] == true {
            return Err(std::io::Error::other("OpenSearch refused some messages").into());
        }
        Ok(())
    }
}

impl MessageSearchEngine for OpenSearch {
    async fn search(&self, query: &EngineQuery) -> laravel::Result<Vec<i64>> {
        let conversations: Vec<i64> =
            query.conversations.iter().map(|scope| scope.conversation_id).collect();

        let result: Value = self.client
            .post(format!("{}/_search", self.url))
            .json(json!({
                "size": query.limit,
                "sort": [{ "id": "desc" }],          // newest first
                "_source": ["id"],
                "query": { "bool": {
                    "must": { "match": { "body": { "query": query.terms, "operator": "and" } } },
                    "filter": [
                        { "terms": { "conversation_id": conversations } },
                        { "range": { "id": { "lt": query.before.unwrap_or(i64::MAX) } } },
                    ],
                } },
            }))
            .ensure_successful()
            .await?
            .json()?;

        let hits = result["hits"]["hits"].as_array().cloned().unwrap_or_default();
        Ok(hits.iter().filter_map(|hit| hit["_source"]["id"].as_i64()).collect())
    }

    async fn index(&self, messages: &[MessageDocument]) -> laravel::Result<()> {
        let lines = messages.iter().flat_map(|message| [
            json!({ "index": { "_id": message.id.to_string() } }),
            json!({
                "id": message.id,
                "conversation_id": message.conversation_id,
                "body": message.body,
            }),
        ]);
        self.bulk(lines.collect()).await
    }

    async fn remove(&self, ids: &[i64]) -> laravel::Result<()> {
        let lines = ids.iter().map(|id| json!({ "delete": { "_id": id.to_string() } }));
        self.bulk(lines.collect()).await
    }
}
```

Register it:

```rust
use musonza_chat::RegistersMessageSearchEngine;

// src/app.rs
.with_services(|app| {
    app.chat_search_engine(OpenSearch::new("http://localhost:9200/chat_messages"));
})
```

OpenSearch creates the index when the first message arrives, with types that suit these queries. Create it yourself first if you want an analyzer for your language on `body`. If your server needs a login, add `.basic_auth(user, password)` to both requests.

Then add the messages you already have, as in [the search guide](../guides/search.md#adding-the-messages-you-already-have).

## Why it's written this way

- **It returns ids, not messages.** The package loads them from the database and leaves out what the searcher may not see, so a stale index can't leak a message.
- **It sorts by `id`, not by relevance.** Pages go by message id, so results in another order would skip messages.
- **It fails when the bulk response reports errors.** The queue then tries the job again. Swallowing the error would leave messages out of search without anyone noticing.
- **It ignores `after`** on each conversation, the point the person can see from. The package checks that anyway.
- **It gives up after two seconds**, and the database answers instead.
