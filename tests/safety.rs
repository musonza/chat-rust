mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, ConversationChanges, NewConversation, OutgoingMessage, Role};
use serde_json::json;

fn with_routes() -> laravel::foundation::ApplicationBuilder {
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

fn create() -> Application {
    with_routes().create()
}

fn small_data() -> Application {
    with_routes().with_env("CHAT_MAX_DATA_BYTES", "64").create()
}

fn unlimited_data() -> Application {
    with_routes().with_env("CHAT_MAX_DATA_BYTES", "0").create()
}

macro_rules! fails_with {
    ($result:expr, $pattern:pat) => {
        matches!(
            $result
                .expect_err("should fail")
                .downcast_ref::<ChatError>(),
            Some($pattern)
        )
    };
}

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };

#[laravel::test(app = create)]
async fn only_admins_edit_a_group(_app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group([user(1), user(2)])
        .created_by(&user(1))
        .name("Trip")
        .start()
        .await?;

    assert!(fails_with!(
        group
            .update_details_as(&user(2), ConversationChanges::new().name("Mine"))
            .await,
        ChatError::NotAllowedToEditConversation
    ));
    assert!(fails_with!(
        group
            .update_details_as(&user(66), ConversationChanges::new().name("Mine"))
            .await,
        ChatError::NotAParticipant(_)
    ));

    group
        .update_details_as(
            &user(1),
            ConversationChanges::new()
                .name("Trip 2027")
                .data(json!({ "emoji": "🏔" })),
        )
        .await?;
    assert_eq!(group.name.as_deref(), Some("Trip 2027"));

    // A new admin can too.
    group.set_role_as(&user(1), &user(2), Role::Admin).await?;
    group
        .update_details_as(&user(2), ConversationChanges::new().name("Ski trip"))
        .await?;

    let reloaded = musonza_chat::Conversation::find_or_fail(group.id).await?;
    assert_eq!(reloaded.name.as_deref(), Some("Ski trip"));
    assert_eq!(reloaded.data, Some(json!({ "emoji": "🏔" })));

    Ok(())
}

#[laravel::test(app = create)]
async fn either_person_edits_a_direct_conversation(_app: Application) -> laravel::Result<()> {
    let mut direct = NewConversation::direct(&user(1), &user(2)).start().await?;

    direct
        .update_details_as(
            &user(2),
            ConversationChanges::new().data(json!({ "pinned": true })),
        )
        .await?;
    assert_eq!(direct.data, Some(json!({ "pinned": true })));

    Ok(())
}

#[laravel::test(app = create)]
async fn members_cannot_rename_through_the_api(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)])
        .created_by(&user(1))
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", group.id);

    app.patch(&base)
        .acting_as(&BOB)
        .json(json!({ "name": "Bob's group" }))
        .await
        .assert_forbidden();

    app.patch(&base)
        .acting_as(&ALICE)
        .json(json!({ "name": "Alice's group" }))
        .await
        .assert_ok()
        .assert_json_path("name", "Alice's group");

    Ok(())
}

#[laravel::test(app = small_data)]
async fn data_is_capped(app: Application) -> laravel::Result<()> {
    let big = json!({ "blob": "x".repeat(100) });

    assert!(fails_with!(
        NewConversation::group([user(1), user(2)])
            .data(big.clone())
            .start()
            .await,
        ChatError::DataTooLarge { max_bytes: 64 }
    ));

    let mut group = NewConversation::group([user(1), user(2)])
        .created_by(&user(1))
        .data(json!({ "small": true }))
        .start()
        .await?;

    assert!(fails_with!(
        group
            .update_details(ConversationChanges::new().data(big.clone()))
            .await,
        ChatError::DataTooLarge { .. }
    ));
    assert!(fails_with!(
        group
            .send(&user(1), OutgoingMessage::text("hi").data(big.clone()))
            .await,
        ChatError::DataTooLarge { .. }
    ));
    group
        .send(
            &user(1),
            OutgoingMessage::text("hi").data(json!({ "ok": 1 })),
        )
        .await?;

    let base = format!("/api/chat/conversations/{}", group.id);
    app.patch(&base)
        .acting_as(&ALICE)
        .json(json!({ "data": big }))
        .await
        .assert_unprocessable();
    app.post(format!("{base}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "hi", "data": { "blob": "x".repeat(100) } }))
        .await
        .assert_unprocessable();
    app.post("/api/chat/conversations")
        .acting_as(&ALICE)
        .json(json!({ "participant_ids": [2], "data": { "blob": "x".repeat(100) } }))
        .await
        .assert_unprocessable();

    Ok(())
}

#[laravel::test(app = unlimited_data)]
async fn zero_turns_the_cap_off(_app: Application) -> laravel::Result<()> {
    NewConversation::group([user(1), user(2)])
        .data(json!({ "blob": "x".repeat(100_000) }))
        .start()
        .await?;

    Ok(())
}

#[laravel::test(app = common::create)]
async fn names_and_types_that_dont_fit_are_refused(_app: Application) -> laravel::Result<()> {
    let longest = "é".repeat(255);
    let too_long = "é".repeat(256);

    let mut group = NewConversation::group([user(1), user(2)])
        .name(&longest)
        .start()
        .await?;
    assert_eq!(group.name.as_deref(), Some(longest.as_str()));

    let started = NewConversation::group([user(1), user(2)])
        .name(&too_long)
        .start()
        .await;
    let renamed = group
        .update_details(ConversationChanges::new().name(&too_long))
        .await;
    for error in [started.unwrap_err(), renamed.unwrap_err()] {
        assert!(matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::NameTooLong)
        ));
    }

    group
        .send(&user(1), OutgoingMessage::text("Hi").kind(&longest))
        .await?;
    let error = group
        .send(&user(1), OutgoingMessage::text("Hi").kind(&too_long))
        .await
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::MessageTypeTooLong)
    ));

    Ok(())
}

/// PostgreSQL can't store a NUL character in text, so a client that sent one
/// used to get a 500.
#[laravel::test(app = common::create)]
async fn nul_characters_are_dropped_everywhere(_app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group([user(1), user(2)])
        .name("Te\0am")
        .start()
        .await?;
    assert_eq!(group.name.as_deref(), Some("Team"));

    group
        .update_details(ConversationChanges::new().name("Cr\0ew"))
        .await?;
    assert_eq!(group.name.as_deref(), Some("Crew"));

    let message = group
        .send(&user(1), OutgoingMessage::text("Hi").kind("no\0te"))
        .await?;
    assert_eq!(message.kind, "note");

    assert!(message.react(&user(2), "li\0ke").await?);
    assert!(message.has_reacted(&user(2), Some("li\0ke")).await?);
    assert_eq!(message.reactions().await?[0].reaction, "like");
    assert!(message.unreact(&user(2), "li\0ke").await?);
    assert!(message.react(&user(2), "\0").await.is_err());

    message.flag(&user(2), Some("sp\0am")).await?;
    assert_eq!(message.flags().await?[0].reason.as_deref(), Some("spam"));

    Ok(())
}
