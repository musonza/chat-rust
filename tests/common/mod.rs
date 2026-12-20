#![allow(dead_code)]

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use musonza_chat::{ChatServiceProvider, ParticipantRef};

pub fn configure() -> ApplicationBuilder {
    let url = format!(
        "sqlite://{}/chat.sqlite?mode=rwc",
        env!("CARGO_TARGET_TMPDIR")
    );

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
