#![allow(dead_code)]

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use musonza_chat::{ChatServiceProvider, ParticipantRef};

pub fn configure() -> ApplicationBuilder {
    // Set TEST_DATABASE_URL to run the tests on another database, such as
    // postgres://postgres:postgres@127.0.0.1/chat_test. SQLite is the default.
    let url = std::env::var("TEST_DATABASE_URL").unwrap_or_else(|_| {
        format!(
            "sqlite://{}/chat.sqlite?mode=rwc",
            env!("CARGO_TARGET_TMPDIR")
        )
    });

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", url)
        .with_providers(|providers| {
            providers.add(ChatServiceProvider);
        })
        .refresh_database()
}

pub fn create() -> Application {
    configure().create()
}

pub fn user(id: i64) -> ParticipantRef {
    ParticipantRef::new("user", id)
}
