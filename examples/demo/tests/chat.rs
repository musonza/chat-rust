use std::sync::LazyLock;

use anthropic::transport::mock::MockHttpClient;
use anthropic::types::beta::messages::BetaMessage;
use anthropic::types::shared::ErrorType;
use app::chat::{Ada, Claude};
use app::models::User;
use laravel::testing::prelude::*;
use musonza_chat::{Conversation, MessagePage, Messageable, ParticipantRef, RegistersBots};

async fn seeded(app: &Application) -> laravel::Result<Vec<User>> {
    app.seed(app::seeders::database).await;
    User::query().order_by(User::id).get().await
}

/// Opens `user`'s direct conversation with Ada, and returns its id.
async fn chat_with_ada(app: &Application, user: &User) -> i64 {
    let started = app
        .post("/api/chat/conversations")
        .acting_as(user)
        .json(json!({ "participant_ids": [{ "kind": "bot", "id": "1" }], "direct": true }))
        .await;
    started.assert_successful();
    started.json()["id"].as_i64().unwrap()
}

#[laravel::test]
async fn guests_are_sent_to_sign_in(app: Application) {
    app.get("/chat").await.assert_redirect_to("/login");
}

#[laravel::test]
async fn the_sign_in_page_lists_the_demo_people(app: Application) -> laravel::Result<()> {
    seeded(&app).await?;

    let page = app.get("/login").await;
    page.assert_ok().assert_see("Alice Moyo").assert_see("Dan Sibanda");

    Ok(())
}

#[laravel::test]
async fn the_seeded_group_has_history_and_ada(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];

    let inbox = app.get("/api/chat/conversations").acting_as(alice).await;
    inbox.assert_ok();
    let entries = inbox.json();
    let team = entries
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["conversation"]["name"] == "Launch team")
        .expect("the Launch team group");
    let members: Vec<_> = team["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["details"]["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(members.contains(&"Ada".to_owned()));
    assert!(members.contains(&"Bob Ncube".to_owned()));

    Ok(())
}

#[laravel::test]
async fn ada_streams_her_reply_and_saves_it(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];
    let broadcasts = laravel::broadcast::fake();

    let id = chat_with_ada(&app, alice).await;

    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(alice)
        .json(json!({ "body": "hello" }))
        .await
        .assert_created();

    assert_eq!(broadcasts.broadcast_named("BotReplyStarted").len(), 1);
    assert!(!broadcasts.broadcast_named("BotReplyDelta").is_empty());

    let conversation = Conversation::find_or_fail(id).await?;
    let page = conversation.messages_for(alice, MessagePage::latest(5)).await?;
    assert_eq!(page[0].sender(), ParticipantRef::new("bot", 1));
    assert!(page[0].body.starts_with("Hello! I'm Ada"));
    assert!(conversation.has_participant(&alice.participant_ref()).await?);

    Ok(())
}

// Ada with a mock Claude. Each test has its own mock, since tests run in parallel.

static CLAUDE_ANSWERS: LazyLock<MockHttpClient> = LazyLock::new(MockHttpClient::new);
static CLAUDE_FAILS: LazyLock<MockHttpClient> = LazyLock::new(MockHttpClient::new);
static CLAUDE_IN_GROUPS: LazyLock<MockHttpClient> = LazyLock::new(MockHttpClient::new);

/// The seeder's `@ada what can you do?` gets this answer.
const SEEDED_ANSWER: &str = "I answer questions about this demo.";

fn with_claude(mock: &'static MockHttpClient) -> Application {
    mock.push_message_stream(BetaMessage::mock(SEEDED_ANSWER));

    app::testing::configure()
        .with_services(move |app| {
            app.chat_bots()
                .add(Ada::with_claude(Claude::new(mock.client(), "claude-opus-5-5")));
        })
        .create()
}

fn answering_claude() -> Application {
    with_claude(&CLAUDE_ANSWERS)
}

fn failing_claude() -> Application {
    with_claude(&CLAUDE_FAILS)
}

fn group_claude() -> Application {
    with_claude(&CLAUDE_IN_GROUPS)
}

async fn ask_ada(app: &Application, alice: &User, body: &str) -> laravel::Result<Conversation> {
    let id = chat_with_ada(app, alice).await;

    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(alice)
        .json(json!({ "body": body }))
        .await
        .assert_created();

    Conversation::find_or_fail(id).await
}

#[laravel::test(app = answering_claude)]
async fn ada_answers_with_claude_when_it_is_set_up(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];
    let broadcasts = laravel::broadcast::fake();
    CLAUDE_ANSWERS.push_message_stream(BetaMessage::mock("Hi Alice, I'm Ada."));

    let conversation = ask_ada(&app, alice, "hello").await?;

    let page = conversation.messages_for(alice, MessagePage::latest(1)).await?;
    assert_eq!(page[0].sender(), ParticipantRef::new("bot", 1));
    assert_eq!(page[0].body, "Hi Alice, I'm Ada.");
    assert!(!broadcasts.broadcast_named("BotReplyDelta").is_empty());

    let request = CLAUDE_ANSWERS.last_request().json();
    assert_eq!(request["model"], "claude-opus-5-5");
    assert_eq!(request["stream"], true);
    assert_eq!(request["fallbacks"], "default");
    assert_eq!(request["output_config"]["effort"], "low");
    let messages = request["messages"].as_array().unwrap();
    assert_eq!(messages.last().unwrap()["role"], "user");
    assert_eq!(messages.last().unwrap()["content"], "hello");

    Ok(())
}

#[laravel::test(app = failing_claude)]
async fn ada_says_so_when_claude_fails(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];
    CLAUDE_FAILS.push_api_error(401, ErrorType::Authentication, "invalid x-api-key");

    let conversation = ask_ada(&app, alice, "hello").await?;

    let page = conversation.messages_for(alice, MessagePage::latest(1)).await?;
    assert_eq!(page[0].sender(), ParticipantRef::new("bot", 1));
    assert!(page[0].body.starts_with("Sorry, I couldn't get an answer from Claude"));

    Ok(())
}

#[laravel::test(app = group_claude)]
async fn claude_sees_who_said_what_in_groups(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];
    CLAUDE_IN_GROUPS.push_message_stream(BetaMessage::mock("On it."));

    let inbox = app.get("/api/chat/conversations").acting_as(alice).await.json();
    let team = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["conversation"]["name"] == "Launch team")
        .expect("the Launch team group");
    let id = team["conversation"]["id"].as_i64().unwrap();

    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(alice)
        .json(json!({ "body": "@ada what's left?" }))
        .await
        .assert_created();

    let request = CLAUDE_IN_GROUPS.last_request().json();
    let messages = request["messages"].as_array().unwrap();
    assert_eq!(messages[0]["role"], "user");
    assert!(
        messages
            .iter()
            .any(|m| m["role"] == "assistant" && m["content"] == SEEDED_ANSWER),
        "{messages:?}"
    );
    let last = messages.last().unwrap();
    assert_eq!(last["role"], "user");
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .ends_with("Alice Moyo: @ada what's left?"),
        "{last}"
    );

    Ok(())
}
