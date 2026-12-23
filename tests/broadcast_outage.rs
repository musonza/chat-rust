//! Reverb is unreachable, and broadcasts are published by the code that
//! causes them (the `sync` queue).

mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::event::Event;
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel::{broadcast, db};
use musonza_chat::events::{MessageSent, ParticipantsJoined};
use musonza_chat::{
    Bot, BotTurn, Conversation, MessagePage, Messageable, NewConversation, OutgoingMessage,
    ParticipantRef, RegistersBots,
};
use serde_json::json;

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };

struct Echo;

impl Bot for Echo {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", 1)
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        Ok(Some(format!("echo: {}", turn.message.body).into()))
    }
}

fn configure() -> laravel::foundation::ApplicationBuilder {
    common::configure()
        .with_env("BROADCAST_CONNECTION", "reverb")
        .with_env("REVERB_APP_ID", "chat-test")
        .with_env("REVERB_APP_KEY", "chat-key")
        .with_env("REVERB_APP_SECRET", "chat-secret")
        // Nothing listens on port 1, so every publish is refused.
        .with_env("REVERB_HOST", "127.0.0.1")
        .with_env("REVERB_PORT", "1")
        .with_env("REVERB_SCHEME", "http")
        .with_services(|app| {
            app.instance(HeaderGuard);
            app.chat_bots().add(Echo);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .prefix("/chat")
                    .group(|route| {
                        musonza_chat::http::routes::<User>(route);
                    });
            });
        })
}

fn create() -> Application {
    configure().create()
}

async fn refuse(_event: Event<MessageSent>) -> laravel::Result<()> {
    Err(laravel::abort_with(418, "The listener failed."))
}

fn with_a_failing_listener() -> Application {
    configure()
        .with_events(|events, _| {
            events.listen(refuse);
        })
        .create()
}

#[laravel::test(app = create)]
async fn requests_succeed_and_report_the_failure(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let path = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{path}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "Hi Bob" }))
        .await
        .assert_created()
        .assert_reported::<client::Error>();

    app.post(format!("{path}/read"))
        .acting_as(&BOB)
        .await
        .assert_no_content()
        .assert_reported::<client::Error>();

    let page = conversation
        .messages_for(&user(2), MessagePage::default())
        .await?;
    assert_eq!(page.len(), 1);

    Ok(())
}

/// The message bodies in `conversation`, newest first.
async fn bodies(conversation: &Conversation) -> laravel::Result<Vec<String>> {
    let page = conversation
        .messages_for(&user(1), MessagePage::default())
        .await?;

    Ok(page.into_iter().map(|message| message.body).collect())
}

#[laravel::test(app = create)]
async fn bots_still_reply(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &ParticipantRef::new("bot", 1))
        .start()
        .await?;

    conversation.send(&user(1), "Anyone there?").await?;

    assert_eq!(
        bodies(&conversation).await?,
        ["echo: Anyone there?", "Anyone there?"]
    );

    Ok(())
}

#[laravel::test(app = create)]
#[expect(clippy::disallowed_methods, reason = "an app's own transaction")]
async fn a_surrounding_transaction_still_succeeds(_app: Application) -> laravel::Result<()> {
    let conversation = db::transaction(async |_| {
        let mut conversation = NewConversation::direct(&user(1), &ParticipantRef::new("bot", 1))
            .start()
            .await?;
        conversation.send(&user(1), "Anyone there?").await?;

        Ok(conversation)
    })
    .await?;

    assert_eq!(
        bodies(&conversation).await?,
        ["echo: Anyone there?", "Anyone there?"]
    );

    Ok(())
}

#[laravel::test(app = with_a_failing_listener)]
async fn a_listeners_own_error_is_still_returned(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    let error = conversation.send(&user(1), "Hello").await.unwrap_err();

    assert_eq!(error.to_string(), "The listener failed.");

    Ok(())
}

#[laravel::test(app = create)]
async fn each_channel_is_published_to_once(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;

    // The event itself goes to the connection that discards it.
    broadcasts.assert_broadcasted_times::<ParticipantsJoined>(1);
    broadcasts.assert_broadcasted_where::<ParticipantsJoined>(|b| b.connection == "discard");

    let mut published: Vec<_> = broadcasts
        .broadcast_named("ParticipantsJoined")
        .into_iter()
        .filter(|b| b.connection == "reverb")
        .flat_map(|b| b.channels.clone())
        .collect();
    published.sort();
    assert_eq!(
        published,
        [
            format!("private-chat.conversations.{}.0", conversation.id),
            "private-chat.participants.user.1".to_owned(),
            "private-chat.participants.user.2".to_owned(),
        ]
    );

    app.post(format!(
        "/api/chat/conversations/{}/messages",
        conversation.id
    ))
    .acting_as(&ALICE)
    .header("x-socket-id", "123.456")
    .json(json!({ "body": "Hi Bob" }))
    .await
    .assert_created();

    let sent: Vec<_> = broadcasts
        .broadcast_named("MessageSent")
        .into_iter()
        .filter(|b| b.connection == "reverb")
        .collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].socket.as_deref(), Some("123.456"));
    assert_eq!(sent[0].payload["message"]["body"], "Hi Bob");

    Ok(())
}
