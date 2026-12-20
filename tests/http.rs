mod common;

use laravel::auth::{Authenticatable, Authenticate, RequestGuard};
use laravel::hash::PasswordHash;
use laravel::testing::prelude::*;
use musonza_chat::{Messageable, NewConversation, ParticipantRef};
use serde_json::{Value, json};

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

fn create() -> Application {
    configure().create()
}

fn configure() -> laravel::foundation::ApplicationBuilder {
    common::configure()
        .with_services(|app| {
            app.instance(HeaderGuard);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .prefix("/chat")
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .group(|route| {
                        musonza_chat::http::routes::<User>(route);
                    });
            });
        })
}

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };
const CAROL: User = User { id: 3 };
const MALLORY: User = User { id: 66 };

fn id_of(body: &Value) -> i64 {
    body["id"].as_i64().expect("an id")
}

#[laravel::test(app = create)]
async fn guests_are_turned_away(app: Application) {
    app.get("/api/chat/conversations")
        .await
        .assert_unauthorized();
}

#[laravel::test(app = create)]
async fn starting_a_group_includes_the_user(app: Application) {
    let response = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2, 3], "name": "Trip" }))
        .await;

    response
        .assert_created()
        .assert_json(json!({ "name": "Trip", "private": true, "unread_count": 0 }))
        .assert_json_count_at("participants", 3)
        .assert_json_path("participants.0.messageable_id", 1);
}

#[laravel::test(app = create)]
async fn a_direct_conversation_is_found_again(app: Application) {
    let first = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2], "direct": true }))
        .await;
    first.assert_created();

    let again = app
        .post("/api/chat/conversations")
        .acting_as(&BOB)
        .json(json!({ "participant_ids": [1], "direct": true }))
        .await;
    again.assert_ok();

    assert_eq!(id_of(&first.json()), id_of(&again.json()));

    app.post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2, 3], "direct": true }))
        .await
        .assert_status(422);
}

#[laravel::test(app = create)]
async fn messages_flow_through_the_api(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    for body in ["One", "Two", "Three"] {
        app.post(format!("{base}/messages"))
            .acting_as(&ALICE)
            .json(json!({ "body": body }))
            .await
            .assert_created()
            .assert_json(json!({ "body": body, "type": "text", "sender_id": 1 }));
    }

    // Bob's inbox shows three unread.
    app.get("/api/chat/conversations")
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json_path("0.conversation.id", conversation.id)
        .assert_json_path("0.unread_count", 3);

    // Cursor paging, newest first.
    let page = app
        .get(format!("{base}/messages?limit=2"))
        .acting_as(&BOB)
        .await;
    page.assert_ok()
        .assert_json_count_at("", 2)
        .assert_json_path("0.body", "Three")
        .assert_json_path("1.body", "Two");

    let before = page.json()[1]["id"].as_i64().unwrap();
    app.get(format!("{base}/messages?before={before}"))
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 1)
        .assert_json_path("0.body", "One");

    app.post(format!("{base}/read"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    app.get(&base)
        .acting_as(&BOB)
        .await
        .assert_json_path("unread_count", 0);

    Ok(())
}

#[laravel::test(app = create)]
async fn strangers_cannot_see_or_post(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::direct(&ALICE.participant_ref(), &BOB.participant_ref())
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.get(&base).acting_as(&MALLORY).await.assert_not_found();
    app.get(format!("{base}/messages"))
        .acting_as(&MALLORY)
        .await
        .assert_not_found();
    app.post(format!("{base}/messages"))
        .acting_as(&MALLORY)
        .json(json!({ "body": "Let me in" }))
        .await
        .assert_not_found();

    app.post(format!("{base}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "" }))
        .await
        .assert_status(422);

    Ok(())
}

#[laravel::test(app = create)]
async fn members_manage_the_group(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{base}/participants"))
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [3] }))
        .await
        .assert_ok()
        .assert_json_count_at("participants", 3);

    app.patch(&base)
        .acting_as(&CAROL)
        .json(json!({ "name": "Renamed" }))
        .await
        .assert_ok()
        .assert_json_path("name", "Renamed");

    // Bob leaves.
    app.delete(format!("{base}/participants/2"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    app.get(&base).acting_as(&BOB).await.assert_not_found();

    Ok(())
}

#[laravel::test(app = create)]
async fn archive_and_clear(app: Application) -> laravel::Result<()> {
    let mut conversation =
        NewConversation::direct(&ALICE.participant_ref(), &BOB.participant_ref())
            .start()
            .await?;
    conversation.send(&ALICE, "Hi").await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{base}/archive"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    app.get("/api/chat/conversations")
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 0);
    app.get("/api/chat/conversations?archived=true")
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 1);

    app.delete(format!("{base}/archive"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    app.get("/api/chat/conversations")
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 1);

    app.post(format!("{base}/clear"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 0);
    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_json_count_at("", 1);

    Ok(())
}

#[laravel::test(app = create)]
async fn reactions_through_the_api(app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([
        ALICE.participant_ref(),
        BOB.participant_ref(),
        CAROL.participant_ref(),
    ])
    .start()
    .await?;
    let message = conversation.send(&ALICE, "Ship it?").await?;
    let base = format!(
        "/api/chat/conversations/{}/messages/{}",
        conversation.id, message.id
    );

    app.post(format!("{base}/reactions"))
        .acting_as(&BOB)
        .json(json!({ "reaction": "👍" }))
        .await
        .assert_ok()
        .assert_json(json!({ "added": true, "reactions": [{ "reaction": "👍", "count": 1, "reacted": true }] }));

    app.post(format!("{base}/reactions"))
        .acting_as(&CAROL)
        .json(json!({ "reaction": "👍" }))
        .await
        .assert_json_path("reactions.0.count", 2);

    // Reactions come back with the messages.
    app.get(format!("/api/chat/conversations/{}/messages", conversation.id))
        .acting_as(&ALICE)
        .await
        .assert_json(json!([{ "id": message.id, "reactions": [{ "reaction": "👍", "count": 2, "reacted": false }] }]));

    app.delete(format!("{base}/reactions/%F0%9F%91%8D"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    assert!(!message.has_reacted(&BOB, None).await?);

    // A message id from another conversation is not found here.
    let mut other = NewConversation::group([ALICE.participant_ref()])
        .start()
        .await?;
    let elsewhere = other.send(&ALICE, "Elsewhere").await?;
    app.post(format!(
        "/api/chat/conversations/{}/messages/{}/reactions",
        conversation.id, elsewhere.id
    ))
    .acting_as(&ALICE)
    .json(json!({ "reaction": "👀" }))
    .await
    .assert_not_found();

    Ok(())
}

#[laravel::test(app = create)]
async fn members_cannot_remove_others_by_default(app: Application) {
    let created = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2, 3] }))
        .await;
    created
        .assert_created()
        .assert_json_path("participants.0.role", "admin");
    let base = format!("/api/chat/conversations/{}", id_of(&created.json()));

    app.delete(format!("{base}/participants/2"))
        .acting_as(&ALICE)
        .await
        .assert_forbidden();
    app.delete(format!("{base}/participants/3"))
        .acting_as(&CAROL)
        .await
        .assert_no_content();
}

#[laravel::test]
async fn admins_can_remove_when_configured() {
    let app = configure()
        .with_envs([("CHAT_MEMBER_REMOVAL", "admins")])
        .create();

    let created = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2, 3] }))
        .await;
    let base = format!("/api/chat/conversations/{}", id_of(&created.json()));

    app.delete(format!("{base}/participants/3"))
        .acting_as(&BOB)
        .await
        .assert_forbidden();

    app.put(format!("{base}/participants/2/role"))
        .acting_as(&BOB)
        .json(json!({ "role": "admin" }))
        .await
        .assert_forbidden();

    app.put(format!("{base}/participants/2/role"))
        .acting_as(&ALICE)
        .json(json!({ "role": "admin" }))
        .await
        .assert_ok()
        .assert_json_path("role", "admin");

    app.delete(format!("{base}/participants/3"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
}

#[laravel::test(app = create)]
async fn a_user_deletes_a_message_for_themselves(app: Application) -> laravel::Result<()> {
    let mut conversation =
        NewConversation::direct(&ALICE.participant_ref(), &BOB.participant_ref())
            .start()
            .await?;
    let message = conversation
        .send(&ALICE.participant_ref(), "Hi Bob")
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);
    let url = format!("{base}/messages/{}", message.id);

    app.delete(&url).acting_as(&BOB).await.assert_no_content();

    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 0);
    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_json_count_at("", 1);
    app.get(&base)
        .acting_as(&BOB)
        .await
        .assert_json_path("unread_count", 0);

    app.post(format!("{url}/restore"))
        .acting_as(&BOB)
        .await
        .assert_no_content();
    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_json_count_at("", 1);

    app.delete(&url)
        .acting_as(&MALLORY)
        .await
        .assert_not_found();
    app.delete(format!("{base}/messages/999999"))
        .acting_as(&BOB)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test(app = create)]
async fn a_user_flags_a_message(app: Application) -> laravel::Result<()> {
    let mut conversation =
        NewConversation::direct(&ALICE.participant_ref(), &BOB.participant_ref())
            .start()
            .await?;
    let message = conversation
        .send(&ALICE.participant_ref(), "Click this link")
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);
    let url = format!("{base}/messages/{}/flag", message.id);

    app.post(&url)
        .acting_as(&BOB)
        .json(json!({ "reason": "Phishing" }))
        .await
        .assert_no_content();

    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_json_path("0.flagged", true);
    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_json_path("0.flagged", false);

    assert_eq!(
        message.flags().await?[0].reason.as_deref(),
        Some("Phishing")
    );

    app.post(&url)
        .acting_as(&ALICE)
        .json(json!({}))
        .await
        .assert_status(422);
    app.post(&url)
        .acting_as(&BOB)
        .json(json!({ "reason": "x".repeat(501) }))
        .await
        .assert_status(422);
    app.post(&url)
        .acting_as(&MALLORY)
        .json(json!({}))
        .await
        .assert_not_found();

    app.delete(&url).acting_as(&BOB).await.assert_no_content();
    assert!(!message.is_flagged().await?);

    // A reason is optional, so the body can be left out.
    app.post(&url).acting_as(&BOB).await.assert_no_content();
    assert!(message.is_flagged_by(&BOB.participant_ref()).await?);

    Ok(())
}
