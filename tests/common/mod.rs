#![allow(dead_code)]

pub mod fuzz;

use laravel::auth::{Authenticatable, RequestGuard};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::testing::prelude::*;
use musonza_chat::{ChatServiceProvider, Messageable, ParticipantRef};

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
