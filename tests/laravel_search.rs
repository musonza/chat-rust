//! `LaravelSearch`, which searches messages with the app's `SEARCH_ENGINE`.
//!
//! Set `TEST_MEILISEARCH_HOST` (such as `http://127.0.0.1:7700`) or
//! `TEST_TYPESENSE_HOST` (such as `127.0.0.1`, with `TYPESENSE_API_KEY`) to
//! also run these against real servers. CI does.
#![cfg(feature = "laravel-search")]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::user;
use laravel::foundation::ApplicationBuilder;
use laravel::model::row;
use laravel::search::{Document, Engine, Hits, Index, Operator, Search};
use laravel::testing::prelude::*;
use musonza_chat::{
    Conversation, EngineQuery, IndexAllMessages, LaravelSearch, Message, MessageDocument,
    MessageSearch, MessageSearchEngine, NewConversation, OnSearchError, Participant,
    RegistersMessageSearchEngine, TABLE_PREFIX, search_messages,
};
use serde_json::Value;

/// A framework engine in memory: each index's documents, by key.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Vec<(i64, Document)>>>);

impl Fake {
    fn keys(&self) -> Vec<i64> {
        self.0.lock().unwrap().iter().map(|entry| entry.0).collect()
    }
}

impl Engine for Fake {
    async fn upsert(&self, index: &Index, documents: &[Document]) -> laravel::Result<()> {
        assert!(index.name.ends_with(&format!("{TABLE_PREFIX}messages")));
        let mut entries = self.0.lock().unwrap();
        for document in documents {
            let key = document.key.as_i64().unwrap();
            entries.retain(|entry| entry.0 != key);
            entries.push((key, document.clone()));
        }
        entries.sort_by_key(|entry| entry.0);

        Ok(())
    }

    async fn delete(&self, _: &Index, keys: &[Value]) -> laravel::Result<()> {
        self.0
            .lock()
            .unwrap()
            .retain(|entry| !keys.contains(&entry.0.into()));

        Ok(())
    }

    async fn search(&self, _: &Index, search: &Search) -> laravel::Result<Hits> {
        assert_eq!(search.sort.len(), 1);
        assert_eq!(search.sort[0].field, "message_id");
        assert!(search.sort[0].descending);

        let entries = self.0.lock().unwrap();
        let keys: Vec<Value> = entries
            .iter()
            .rev()
            .filter(|(_, document)| {
                let body = document.fields["body"].as_str().unwrap();
                search.terms.split(' ').all(|word| body.contains(word))
                    && search.filters.iter().all(|filter| {
                        let value = &document.fields[&filter.field];
                        match filter.operator {
                            Operator::Eq => *value == filter.value,
                            Operator::In => filter.value.as_array().unwrap().contains(value),
                            Operator::Lt => value.as_i64() < filter.value.as_i64(),
                            Operator::Gt => value.as_i64() > filter.value.as_i64(),
                            _ => panic!("unexpected {filter:?}"),
                        }
                    })
            })
            .map(|entry| entry.0.into())
            .take(search.limit.unwrap() as usize)
            .collect();
        let total = keys.len() as u64;

        Ok(Hits::new(keys, total))
    }

    async fn flush(&self, _: &Index) -> laravel::Result<()> {
        self.0.lock().unwrap().clear();
        Ok(())
    }

    async fn sync_index(&self, _: &Index) -> laravel::Result<()> {
        Ok(())
    }

    async fn delete_index(&self, _: &str) -> laravel::Result<bool> {
        Ok(false)
    }
}

fn configure(engine: &str) -> ApplicationBuilder {
    common::configure()
        .with_env("SEARCH_ENGINE", engine)
        .with_services(|app| {
            let fake = Fake::default();
            app.instance(fake.clone());
            app.search().extend("fake", move |_, _| {
                let fake = fake.clone();
                async move { Ok(fake) }
            });
        })
}

/// [`LaravelSearch`] without the fallback to the database, which would hide
/// a failing engine from these tests.
struct Strict;

impl MessageSearchEngine for Strict {
    async fn search(&self, query: &EngineQuery) -> laravel::Result<Vec<i64>> {
        LaravelSearch.search(query).await
    }

    async fn index(&self, messages: &[MessageDocument]) -> laravel::Result<()> {
        LaravelSearch.index(messages).await
    }

    async fn remove(&self, ids: &[i64]) -> laravel::Result<()> {
        LaravelSearch.remove(ids).await
    }

    fn on_error(&self) -> OnSearchError {
        OnSearchError::Refuse
    }

    fn is_enabled(&self) -> laravel::Result<bool> {
        LaravelSearch.is_enabled()
    }
}

fn with_chat(engine: &str) -> ApplicationBuilder {
    configure(engine).with_services(|app| app.chat_search_engine(Strict))
}

fn fake() -> Application {
    with_chat("fake").create()
}

fn not_opted_in() -> Application {
    configure("fake").create()
}

fn on_the_database() -> Application {
    with_chat("database").create()
}

fn ids(messages: &[Message]) -> Vec<i64> {
    messages.iter().map(|message| message.id).collect()
}

async fn direct(a: i64, b: i64) -> laravel::Result<Conversation> {
    NewConversation::direct(&user(a), &user(b)).start().await
}

/// Runs `search` until it finds `expected`, since real engines index a
/// little after they accept a message.
async fn eventually_finds(
    who: i64,
    search: MessageSearch,
    expected: &[i64],
) -> laravel::Result<()> {
    let mut found = Vec::new();
    for _ in 0..100 {
        found = ids(&search_messages(&user(who), search.clone()).await?);
        if found == expected {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    panic!("searching {search:?} found {found:?}, not {expected:?}");
}

/// What must hold on every engine.
async fn finds_newest_first_and_keeps_up() -> laravel::Result<()> {
    let mut friends = direct(1, 2).await?;
    let mut others = direct(2, 3).await?;
    let mut sent = Vec::new();
    for number in 0..12 {
        // The oldest match best, so ranking by relevance would show.
        let more = "dinner friday ".repeat(12 - number);
        sent.push(
            friends
                .send(&user(1), format!("{more} plan {number}"))
                .await?,
        );
    }
    let elsewhere = others.send(&user(3), "dinner friday").await?;
    let partly = friends.send(&user(1), "dinner sometime").await?;
    let newest: Vec<i64> = sent.iter().rev().map(|message| message.id).collect();

    let search = MessageSearch::new("dinner friday");
    eventually_finds(1, search.clone(), &newest).await?;
    eventually_finds(3, search.clone(), &[elsewhere.id]).await?;
    eventually_finds(1, search.clone().limit(5), &newest[..5]).await?;
    eventually_finds(1, search.clone().limit(5).before(newest[4]), &newest[5..10]).await?;
    eventually_finds(1, search.clone().in_conversation(friends.id), &newest).await?;
    eventually_finds(1, MessageSearch::new("sometime"), &[partly.id]).await?;
    let mut everywhere = vec![elsewhere.id];
    everywhere.extend(&newest);
    eventually_finds(2, search.clone(), &everywhere).await?;

    sent[11].edit(&user(1), "breakfast instead").await?;
    sent[10].unsend(&user(1)).await?;
    eventually_finds(1, MessageSearch::new("breakfast"), &[sent[11].id]).await?;
    // No message has both words.
    eventually_finds(1, MessageSearch::new("breakfast plan"), &[]).await?;
    eventually_finds(1, search, &newest[2..]).await
}

#[laravel::test(app = fake)]
async fn searches_through_the_frameworks_engine() -> laravel::Result<()> {
    finds_newest_first_and_keeps_up().await?;

    // Unsent, so the engine was told to forget it.
    let fake = laravel::resolve::<Fake>().await?;
    assert_eq!(fake.keys().len(), 13);

    Ok(())
}

#[laravel::test(app = fake)]
async fn existing_messages_are_added_by_the_job_or_the_command(
    app: Application,
) -> laravel::Result<()> {
    let fake = laravel::resolve::<Fake>().await?;
    let mut friends = direct(1, 2).await?;
    let sent = friends.send(&user(1), "dinner").await?;
    friends
        .send(&user(1), "lunch")
        .await?
        .unsend(&user(1))
        .await?;

    fake.0.lock().unwrap().clear();
    laravel::queue::dispatch(IndexAllMessages::default()).await?;
    assert_eq!(fake.keys(), [sent.id]);

    fake.0.lock().unwrap().clear();
    app.command(&format!("search:import {TABLE_PREFIX}messages"))
        .await
        .assert_successful();
    assert_eq!(fake.keys(), [sent.id]);

    Ok(())
}

#[laravel::test(app = not_opted_in)]
async fn no_message_is_sent_unless_the_app_opts_in() -> laravel::Result<()> {
    let mut friends = direct(1, 2).await?;
    let mut sent = friends.send(&user(1), "dinner").await?;
    sent.edit(&user(1), "lunch").await?;

    assert!(laravel::resolve::<Fake>().await?.keys().is_empty());
    let found = search_messages(&user(2), MessageSearch::new("lunch")).await?;
    assert_eq!(ids(&found), [sent.id]);

    Ok(())
}

#[laravel::test(app = on_the_database)]
async fn the_database_engine_means_the_packages_own_search() -> laravel::Result<()> {
    let mut friends = direct(1, 2).await?;
    let sent = friends.send(&user(1), "dinner on friday").await?;

    // The framework's own database search looks for the terms as one phrase.
    let found = search_messages(&user(2), MessageSearch::new("friday dinner")).await?;
    assert_eq!(ids(&found), [sent.id]);

    Ok(())
}

#[tokio::test]
async fn an_app_on_turbopuffer_does_not_start() {
    let app = with_chat("turbopuffer")
        .with_env("TURBOPUFFER_API_KEY", "key")
        .with_env("TURBOPUFFER_REGION", "gcp-us-central1")
        .create();
    let error = app
        .boot()
        .await
        .expect_err("booting should fail on Turbopuffer");
    assert!(error.to_string().contains("Turbopuffer"), "{error}");
}

// ---------------------------------------------------------------- real servers

/// An app on a real `engine`, with an index of its own.
fn real(engine: &str, prefix: &str) -> ApplicationBuilder {
    let prefix = format!("test_{}_{prefix}_", std::process::id());

    with_chat(engine)
        .with_env("SEARCH_PREFIX", prefix)
        .with_env(
            "MEILISEARCH_HOST",
            std::env::var("TEST_MEILISEARCH_HOST").unwrap_or_default(),
        )
        .with_env(
            "TYPESENSE_HOST",
            std::env::var("TEST_TYPESENSE_HOST").unwrap_or_default(),
        )
        .with_env(
            "TYPESENSE_API_KEY",
            std::env::var("TYPESENSE_API_KEY").unwrap_or_else(|_| "unset".into()),
        )
}

fn meilisearch() -> Application {
    real("meilisearch", "meilisearch").create()
}

fn typesense() -> Application {
    real("typesense", "typesense").create()
}

async fn on_a_real_server(app: &Application) -> laravel::Result<()> {
    app.command(&format!("search:index {TABLE_PREFIX}messages"))
        .await
        .assert_successful();

    let checked = in_a_real_index().await;
    app.command(&format!("search:delete-index {TABLE_PREFIX}messages"))
        .await
        .assert_successful();

    checked
}

async fn in_a_real_index() -> laravel::Result<()> {
    finds_newest_first_and_keeps_up().await?;

    // Someone in 3,000 conversations, with a match in the first and the last.
    let mut first = direct(7, 8).await?;
    let mut expected = vec![first.send(&user(8), "marmalade").await?.id];
    Conversation::insert((0..3_000).map(|_| row!(Conversation { name: "Filler" }))).await?;
    let filler = Conversation::query()
        .filter(Conversation::name.eq("Filler"))
        .pluck(Conversation::id)
        .await?;
    Participant::insert(filler.iter().map(|id| {
        row!(Participant {
            conversation_id: *id,
            messageable_type: "user",
            messageable_id: "7",
        })
    }))
    .await?;
    let mut last = Conversation::find(*filler.iter().max().unwrap())
        .await?
        .unwrap();
    expected.insert(0, last.send(&user(7), "marmalade toast").await?.id);

    eventually_finds(7, MessageSearch::new("marmalade"), &expected).await
}

#[laravel::test(app = meilisearch)]
async fn works_on_meilisearch(app: Application) -> laravel::Result<()> {
    if std::env::var("TEST_MEILISEARCH_HOST").is_err() {
        return Ok(());
    }
    on_a_real_server(&app).await
}

#[laravel::test(app = typesense)]
async fn works_on_typesense(app: Application) -> laravel::Result<()> {
    if std::env::var("TEST_TYPESENSE_HOST").is_err() {
        return Ok(());
    }
    on_a_real_server(&app).await
}
