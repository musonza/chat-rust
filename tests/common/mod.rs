#![allow(dead_code)]
// clippy.toml keeps these out of the package; tests reach both databases.
#![allow(clippy::disallowed_methods)]

pub mod fuzz;
mod mysql;

use laravel::auth::{Authenticatable, RequestGuard};
use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::testing::prelude::*;
use musonza_chat::{ChatServiceProvider, DATABASE_CONNECTION, Messageable, ParticipantRef};

pub fn configure() -> ApplicationBuilder {
    // Set TEST_DATABASE_URL to run the tests on another database, such as
    // postgres://postgres:postgres@127.0.0.1/chat_test.
    //
    // The default is an in-memory SQLite database, one per test. With a file,
    // `refresh_database` lends each test a copy an earlier test has finished
    // with, but the earlier test's connection closes in the background. If it
    // still holds the write lock, the next test fails to boot with "database
    // is locked".
    let mut url = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into());

    // Built with CHAT_DATABASE_CONNECTION, the chat tables go on a database of
    // their own, and the app's has none of them. A query on the wrong one fails.
    let mut chat =
        std::env::var("TEST_CHAT_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into());

    let mut slots = Vec::new();
    if mysql::is_mysql(&url) {
        let slot = mysql::Slot::take(&url);
        url = slot.url.clone();
        slots.push(slot);
    }
    if DATABASE_CONNECTION.is_some() && mysql::is_mysql(&chat) {
        let slot = mysql::Slot::take(&chat);
        chat = slot.url.clone();
        slots.push(slot);
    }

    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", url)
        .with_config(move |config, _| {
            if let Some(name) = DATABASE_CONNECTION {
                config
                    .database
                    .add_connection(name, ConnectionConfig::new(chat));
            }
        })
        .with_providers(|providers| {
            providers.add(ChatServiceProvider);
        });

    if slots.is_empty() {
        app.refresh_database()
    } else {
        mysql::with_new_databases(app, slots)
    }
}

pub fn create() -> Application {
    configure().create()
}

/// The connection the chat tables are on.
pub fn chat_connection() -> laravel::Result<db::Connection> {
    match DATABASE_CONNECTION {
        Some(name) => db::connection(name),
        None => db::default_connection(),
    }
}

/// Creates the table that the `database` queue keeps its jobs in.
pub async fn create_jobs_table() -> laravel::Result<()> {
    db::default_connection()?
        .schema()
        .create("jobs", |table| {
            table.id();
            table.string("queue").index();
            table.long_text("payload");
            table.integer("attempts");
            table.timestamp("reserved_at").nullable();
            table.timestamp("available_at");
            table.timestamp("created_at");
        })
        .await
}

pub fn user(id: i64) -> ParticipantRef {
    ParticipantRef::new("user", id)
}

/// A stand-in for an application's user model.
#[derive(Clone, Debug)]
pub struct User {
    pub id: i64,
}

impl Authenticatable for User {
    type Id = i64;

    fn auth_id(&self) -> i64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id)
    }
}

/// Authenticates test requests by an `X-User` header, the way an app's
/// token guard would.
#[derive(Clone)]
pub struct HeaderGuard;

impl RequestGuard for HeaderGuard {
    type User = User;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<User>> {
        Ok(request
            .header("x-user")
            .and_then(|value| value.parse().ok())
            .map(|id| User { id }))
    }
}
