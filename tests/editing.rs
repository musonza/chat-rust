mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use musonza_chat::events::{MessageEdited, MessageUnsent};
use musonza_chat::{
    ChatError, Message, MessagePage, Messageable, NewConversation, OutgoingMessage,
};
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

fn with_window() -> Application {
    with_routes()
        .with_env("CHAT_EDIT_WINDOW_MINUTES", "5")
        .create()
}

fn encrypting() -> Application {
    with_routes()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

/// Whether `result` failed with the given `ChatError` pattern.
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
const MALLORY: User = User { id: 66 };

#[laravel::test(app = create)]
async fn the_sender_can_edit_a_message(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = conversation.send(&user(1), "Helo").await?;
    assert!(!message.is_edited());

    assert!(message.edit(&user(1), "Hello").await?);
    assert_eq!(message.body, "Hello");
    assert!(message.is_edited());

    let seen = conversation
        .messages_for(&user(2), MessagePage::latest(10))
        .await?;
    assert_eq!(seen[0].body, "Hello");
    assert!(seen[0].edited_at.is_some());

    let channel = format!("private-chat.conversations.{}.0", conversation.id);
    broadcasts.assert_broadcasted_where::<MessageEdited>(|b| {
        b.channels == [channel.clone()]
            && b.payload == json!({ "conversation_id": conversation.id, "message_id": message.id })
    });

    // The same text again changes nothing.
    assert!(!message.edit(&user(1), "Hello").await?);
    broadcasts.assert_broadcasted_times::<MessageEdited>(1);

    Ok(())
}

#[laravel::test(app = create)]
async fn only_the_sender_can_edit_and_not_to_nothing(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let mut message = conversation.send(&user(1), "Mine").await?;

    assert!(fails_with!(
        message.edit(&user(2), "Yours now").await,
        ChatError::NotYourMessage
    ));

    assert!(fails_with!(
        message.edit(&user(1), "   ").await,
        ChatError::EmptyMessage
    ));

    assert!(fails_with!(
        message.unsend(&user(2)).await,
        ChatError::NotYourMessage
    ));

    // Someone who left can't change what they said while they were there.
    conversation.remove_participants(&[user(1)]).await?;
    assert!(fails_with!(
        message.edit(&user(1), "Edited after leaving").await,
        ChatError::NotAParticipant(_)
    ));

    assert_eq!(Message::find_or_fail(message.id).await?.body, "Mine");

    Ok(())
}

#[laravel::test(app = with_window)]
async fn the_edit_window_closes(app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let mut message = conversation.send(&user(1), "First").await?;

    app.travel(4.minutes());
    assert!(message.edit(&user(1), "Second").await?);

    app.travel(2.minutes());
    assert!(fails_with!(
        message.edit(&user(1), "Third").await,
        ChatError::EditWindowClosed
    ));
    assert!(fails_with!(
        message.unsend(&user(1)).await,
        ChatError::EditWindowClosed
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn unsending_empties_a_message_for_everyone(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(2), "Before").await?;
    let mut message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("Oops").data(json!({ "secret": true })),
        )
        .await?;
    message.react(&user(2), "👀").await?;
    assert_eq!(conversation.unread_count(&user(2)).await?, 1);

    message.unsend(&user(1)).await?;
    assert!(message.is_unsent());

    let seen = conversation
        .messages_for(&user(2), MessagePage::latest(10))
        .await?;
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].id, message.id);
    assert_eq!(seen[0].body, "");
    assert!(seen[0].data.is_none());
    assert!(seen[0].unsent_at.is_some());
    assert!(message.reactions().await?.is_empty());

    // An unsent message no longer counts as unread, here or in the inbox.
    assert_eq!(conversation.unread_count(&user(2)).await?, 0);
    assert_eq!(musonza_chat::total_unread(&user(2)).await?, 0);

    broadcasts.assert_broadcasted_where::<MessageUnsent>(|b| {
        b.payload["message_id"] == message.id && b.payload["by"]["id"] == "1"
    });

    // And it can't be edited or unsent again.
    assert!(fails_with!(
        message.edit(&user(1), "Back").await,
        ChatError::MessageUnsent
    ));
    assert!(fails_with!(
        message.unsend(&user(1)).await,
        ChatError::MessageUnsent
    ));

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn edits_are_encrypted_at_rest(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let mut message = conversation.send(&user(1), "Draft").await?;

    message.edit(&user(1), "The real secret").await?;
    assert_eq!(message.body, "The real secret");

    let stored = Message::find_or_fail(message.id).await?;
    assert!(stored.is_encrypted);
    assert!(!stored.body.contains("secret"));

    let seen = conversation
        .messages_for(&user(2), MessagePage::latest(10))
        .await?;
    assert_eq!(seen[0].body, "The real secret");

    // The edit is broadcast without its text, so that never lands in the
    // jobs table.
    broadcasts.assert_broadcasted_times::<MessageEdited>(1);
    broadcasts.assert_broadcasted_where::<MessageEdited>(|b| b.payload.get("message").is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn edit_and_unsend_over_http(app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let message = conversation.send(&ALICE, "Helo").await?;
    let url = format!(
        "/api/chat/conversations/{}/messages/{}",
        conversation.id, message.id
    );

    let edited = app
        .patch(&url)
        .header("x-user", "1")
        .json(json!({ "body": "Hello" }))
        .await;
    edited.assert_ok();
    assert_eq!(edited.json()["body"], "Hello");
    assert!(edited.json()["edited_at"].is_string());

    app.patch(&url)
        .header("x-user", "2")
        .json(json!({ "body": "Hijacked" }))
        .await
        .assert_status(403);
    app.patch(&url)
        .header("x-user", MALLORY.id.to_string())
        .json(json!({ "body": "Hijacked" }))
        .await
        .assert_status(404);
    app.patch(&url)
        .header("x-user", "1")
        .json(json!({ "body": "" }))
        .await
        .assert_status(422);

    app.post(format!("{url}/unsend"))
        .header("x-user", "2")
        .await
        .assert_status(403);
    app.post(format!("{url}/unsend"))
        .header("x-user", "1")
        .await
        .assert_status(204);

    let page = app
        .get(format!(
            "/api/chat/conversations/{}/messages",
            conversation.id
        ))
        .header("x-user", "2")
        .await;
    page.assert_ok();
    assert_eq!(page.json()[0]["body"], "");
    assert!(page.json()[0]["unsent_at"].is_string());

    Ok(())
}

/// Sends and edits a message as long as the routes allow, in characters
/// that take four bytes each, and reads it back.
async fn send_the_longest_message(app: &Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let path = format!("/api/chat/conversations/{}/messages", group.id);
    let (sent, edited) = ("🎉".repeat(65_535), "🚀".repeat(65_535));

    let id = app
        .post(&path)
        .acting_as(&User { id: 1 })
        .json(json!({ "body": sent }))
        .await
        .assert_created()
        .json()["id"]
        .clone();
    let page = group.messages_for(&user(2), MessagePage::latest(1)).await?;
    assert!(page[0].body == sent);

    app.patch(format!("{path}/{id}"))
        .acting_as(&User { id: 1 })
        .json(json!({ "body": edited }))
        .await
        .assert_successful();
    let page = group.messages_for(&user(2), MessagePage::latest(1)).await?;
    assert!(page[0].body == edited);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_longest_message_fits(app: Application) -> laravel::Result<()> {
    send_the_longest_message(&app).await
}

#[laravel::test(app = encrypting)]
async fn the_longest_message_fits_encrypted(app: Application) -> laravel::Result<()> {
    send_the_longest_message(&app).await
}
