mod common;

use common::{HeaderGuard, User};
use laravel::auth::Authenticate;
use laravel::testing::prelude::*;
use musonza_chat::{
    DetailsMap, Messageable, NewConversation, ParticipantDetails, ParticipantRef, details_fn,
};
use serde_json::{Value, json};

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
        .assert_json_path("participants.0.messageable_id", "1");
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
async fn a_user_can_message_themselves(app: Application) {
    let notes = json!({ "participant_ids": [1], "direct": true });
    let first = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(notes.clone())
        .await;
    first
        .assert_created()
        .assert_json(json!({ "direct_key": "user:1|user:1", "participant_count": 1 }))
        .assert_json_count_at("participants", 1);
    let id = id_of(&first.json());

    let again = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(notes)
        .await;
    again.assert_ok();
    assert_eq!(id_of(&again.json()), id);

    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "Book the flights" }))
        .await
        .assert_created();
    app.get("/api/chat/conversations")
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_path("0.unread_count", 0)
        .assert_json_path("0.participant_count", 1);
    app.get(format!("/api/chat/conversations/{id}"))
        .acting_as(&BOB)
        .await
        .assert_not_found();

    // Nobody named is a mistake, not a conversation with oneself.
    app.post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [], "direct": true }))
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
            .assert_json(json!({ "body": body, "type": "text", "sender_id": "1" }));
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

    // Only admins rename a group.
    app.patch(&base)
        .acting_as(&CAROL)
        .json(json!({ "name": "Renamed" }))
        .await
        .assert_forbidden();
    conversation
        .set_role_unchecked(&ALICE, musonza_chat::Role::Admin)
        .await?;
    app.patch(&base)
        .acting_as(&ALICE)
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

fn admins_manage_members() -> Application {
    configure()
        .with_env("CHAT_MEMBER_REMOVAL", "admins")
        .create()
}

#[laravel::test(app = admins_manage_members)]
async fn with_admins_only_admins_add_people(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([BOB.participant_ref()])
        .created_by(&ALICE)
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{base}/participants"))
        .acting_as(&BOB)
        .json(json!({ "participant_ids": [3] }))
        .await
        .assert_status(403);

    app.post(format!("{base}/participants"))
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [3] }))
        .await
        .assert_ok()
        .assert_json_count_at("participants", 3);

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
        .assert_status(403);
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
        .assert_status(403);

    app.put(format!("{base}/participants/2/role"))
        .acting_as(&BOB)
        .json(json!({ "role": "admin" }))
        .await
        .assert_status(403);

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

// ------------------------------------------------------- participant details

/// Knows users 1 and 2 by name; user 3 is unknown to it.
fn with_details() -> laravel::foundation::ApplicationBuilder {
    configure().with_services(|app| {
        app.instance_as::<dyn ParticipantDetails>(details_fn(
            |people: Vec<ParticipantRef>| async move {
                Ok(people
                    .into_iter()
                    .filter_map(|who| {
                        let name = match (who.kind.as_str(), who.id.as_str()) {
                            ("user", "1") => "Alice",
                            ("user", "2") => "Bob",
                            _ => return None,
                        };
                        Some((who, json!({ "name": name })))
                    })
                    .collect::<DetailsMap>())
            },
        ));
    })
}

#[laravel::test(app = create)]
async fn details_are_null_without_a_hook(app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&ALICE, &BOB).start().await?;
    conversation.send(&ALICE, "Hi").await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.get(&base)
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json_path("participants.0.details", Value::Null);
    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_json_path("0.sender_details", Value::Null);

    Ok(())
}

fn details_app() -> Application {
    with_details().create()
}

#[laravel::test(app = details_app)]
async fn the_hook_fills_in_participants_and_senders(app: Application) -> laravel::Result<()> {
    let created = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2, 3], "name": "Trip" }))
        .await;
    created
        .assert_created()
        .assert_json_path("participants.0.details.name", "Alice")
        .assert_json_path("participants.1.details.name", "Bob")
        .assert_json_path("participants.2.details", Value::Null);
    let base = format!("/api/chat/conversations/{}", id_of(&created.json()));

    app.post(format!("{base}/messages"))
        .acting_as(&BOB)
        .json(json!({ "body": "Hello" }))
        .await
        .assert_created()
        .assert_json_path("sender_details.name", "Bob");

    app.post(format!("{base}/messages"))
        .acting_as(&CAROL)
        .json(json!({ "body": "Hey" }))
        .await
        .assert_created()
        .assert_json_path("sender_details", Value::Null);

    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_path("0.sender_details", Value::Null)
        .assert_json_path("1.sender_details.name", "Bob");

    app.put(format!("{base}/participants/2/role"))
        .acting_as(&ALICE)
        .json(json!({ "role": "admin" }))
        .await
        .assert_ok()
        .assert_json_path("details.name", "Bob");

    Ok(())
}

#[laravel::test(app = details_app)]
async fn the_inbox_shows_who_each_conversation_is_with(app: Application) -> laravel::Result<()> {
    let mut dm = NewConversation::direct(&ALICE, &BOB).start().await?;
    dm.send(&BOB, "Ping").await?;

    app.get("/api/chat/conversations")
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_path("0.conversation.id", dm.id)
        .assert_json_count_at("0.participants", 2)
        .assert_json_path("0.participants.1.details.name", "Bob");

    Ok(())
}

static HOOK_CALLS: std::sync::Mutex<Vec<Vec<ParticipantRef>>> = std::sync::Mutex::new(Vec::new());

fn counting_app() -> Application {
    configure()
        .with_services(|app| {
            app.instance_as::<dyn ParticipantDetails>(details_fn(|people: Vec<ParticipantRef>| {
                HOOK_CALLS.lock().unwrap().push(people);
                async { Ok(DetailsMap::new()) }
            }));
        })
        .create()
}

#[laravel::test(app = counting_app)]
async fn the_hook_is_asked_once_per_response_without_duplicates(
    app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    for _ in 0..3 {
        conversation.send(&ALICE, "Again").await?;
    }
    conversation.send(&BOB, "Fine").await?;

    // Count only the calls this request makes.
    HOOK_CALLS.lock().unwrap().clear();

    app.get(format!(
        "/api/chat/conversations/{}/messages",
        conversation.id
    ))
    .acting_as(&BOB)
    .await
    .assert_ok();

    let calls = HOOK_CALLS.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0],
        vec![ALICE.participant_ref(), BOB.participant_ref()]
    );

    Ok(())
}

fn encrypting_app() -> Application {
    configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

#[laravel::test(app = encrypting_app)]
async fn encrypted_messages_read_as_plain_text(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::direct(&ALICE, &BOB).start().await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{base}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "Secret" }))
        .await
        .assert_created()
        .assert_json(json!({ "body": "Secret", "is_encrypted": true }));

    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json_path("0.body", "Secret");

    Ok(())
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

#[laravel::test(app = create)]
async fn conversations_and_messages_carry_their_extras(app: Application) {
    let created = app
        .post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({
            "participant_ids": [2],
            "name": "Lobby",
            "public": true,
            "data": { "topic": "general" },
        }))
        .await;
    created
        .assert_created()
        .assert_json(json!({ "private": false, "data": { "topic": "general" } }));
    let base = format!("/api/chat/conversations/{}", id_of(&created.json()));

    // Alice started the group, so she is its admin and Bob is not.
    app.patch(&base)
        .acting_as(&BOB)
        .json(json!({ "data": { "topic": "random" } }))
        .await
        .assert_forbidden();
    app.patch(&base)
        .acting_as(&ALICE)
        .json(json!({ "data": { "topic": "random" } }))
        .await
        .assert_ok()
        .assert_json(json!({ "name": "Lobby", "data": { "topic": "random" } }));

    app.post(format!("{base}/messages"))
        .acting_as(&BOB)
        .json(json!({ "body": "map.png", "type": "image", "data": { "width": 640 } }))
        .await
        .assert_created()
        .assert_json(json!({ "body": "map.png", "type": "image", "data": { "width": 640 } }));

    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_json_path("0.type", "image")
        .assert_json_path("0.data.width", 640);
}

#[laravel::test]
async fn any_member_can_remove_when_configured() {
    let app = configure()
        .with_envs([("CHAT_MEMBER_REMOVAL", "any_member")])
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
        .assert_no_content();
    app.get(&base).acting_as(&CAROL).await.assert_not_found();
}
