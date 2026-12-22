//! The database connection the package's tables are on. Which one is compiled
//! in, so CI also runs every test with `CHAT_DATABASE_CONNECTION` set. The
//! tests that need a second database pass without checking anything otherwise.
#![allow(clippy::disallowed_methods)]

mod common;

use common::user;
use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::testing::prelude::*;
use musonza_chat::{
    ChatServiceProvider, DATABASE_CONNECTION, MessagePage, NewConversation, TABLE_PREFIX,
};

#[laravel::test(app = common::create)]
async fn the_apps_database_has_no_chat_tables(_app: Application) -> laravel::Result<()> {
    if DATABASE_CONNECTION.is_none() {
        return Ok(());
    }

    let tables = db::default_connection()?.schema().tables().await?;
    let chat: Vec<_> = tables
        .iter()
        .filter(|table| table.name.starts_with(TABLE_PREFIX))
        .collect();
    assert!(chat.is_empty(), "{chat:?}");

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_chat_message_outlives_the_apps_rolled_back_transaction(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;

    let mut transaction = db::begin().await?;
    transaction
        .scope(async |_| conversation.send(&user(1), "Hello").await)
        .await?;
    transaction.rollback().await?;

    let sent = conversation
        .messages_for(&user(1), MessagePage::default())
        .await?
        .len();
    assert_eq!(sent, usize::from(DATABASE_CONNECTION.is_some()));

    Ok(())
}

/// An app with a new database of its own, and its chat tables in `file`.
fn app_on(name: &'static str, file: &std::path::Path) -> Application {
    let url = format!("sqlite://{}?mode=rwc", file.display());

    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", "sqlite::memory:")
        .with_config(move |config, _| {
            config
                .database
                .add_connection(name, ConnectionConfig::new(url));
        })
        .with_providers(|providers| {
            providers.add(ChatServiceProvider);
        })
        .create()
}

#[laravel::test]
async fn migrating_a_new_app_database_keeps_the_chat_tables() -> laravel::Result<()> {
    let Some(name) = DATABASE_CONNECTION else {
        return Ok(());
    };
    let file = std::env::temp_dir().join(format!("chat-connection-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&file);

    let first = app_on(name, &file);
    let id = first
        .scope(async || {
            db::migrate().await?;
            let conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
            Ok::<_, laravel::Error>(conversation.id)
        })
        .await?;

    // As after `migrate:fresh`, or in another app on the same chat database.
    let second = app_on(name, &file);
    second
        .scope(async || {
            db::migrate().await?;
            musonza_chat::Conversation::find(id).await?;
            Ok::<_, laravel::Error>(())
        })
        .await?;

    std::fs::remove_file(&file).ok();

    Ok(())
}

#[laravel::test]
async fn a_connection_other_than_the_compiled_one_refuses_to_boot() {
    let app = common::configure()
        .with_env("CHAT_DATABASE_CONNECTION", "another")
        .create();

    let error = app
        .boot()
        .await
        .expect_err("boot should fail with a connection the queries don't use")
        .to_string();
    assert!(
        error.contains("CHAT_DATABASE_CONNECTION is `another`"),
        "{error}"
    );
}

#[laravel::test]
async fn a_connection_the_app_does_not_define_refuses_to_boot() {
    let Some(name) = DATABASE_CONNECTION else {
        return;
    };
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(ChatServiceProvider);
        })
        .create();

    let error = app.boot().await.expect_err("no such connection");
    assert!(
        error.to_string().contains(&format!("connection `{name}`")),
        "{error}"
    );
}
