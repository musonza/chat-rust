//! Saving a message to one's own notes.

mod common;

use common::{HeaderGuard, User, user};
use futures_util::TryStreamExt;
use laravel::auth::Authenticate;
use laravel::testing::prelude::*;
use laravel::{broadcast, storage};
use musonza_chat::events::MessageSent;
use musonza_chat::{
    ChatError, Conversation, InboxOptions, Message, MessagePage, MessageSearch, NewAttachment,
    NewConversation, OutgoingMessage, ParticipantDetails, ParticipantRef, details_fn, inbox,
    search_messages,
};
use serde_json::{Value, json};

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };
const CAROL: User = User { id: 3 };

fn create() -> Application {
    common::configure()
        .with_services(|app| {
            app.instance(HeaderGuard);
            app.instance_as::<dyn ParticipantDetails>(details_fn(
                |people: Vec<ParticipantRef>| async move {
                    Ok(people
                        .into_iter()
                        .filter(|who| who.id.as_str() == "2")
                        .map(|who| (who, json!({ "name": "Bob" })))
                        .collect())
                },
            ));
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
        .create()
}

fn encrypting() -> Application {
    common::configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

macro_rules! assert_fails_with {
    ($result:expr, $pattern:pat) => {
        assert!(matches!(
            $result
                .expect_err("should fail")
                .downcast_ref::<ChatError>(),
            Some($pattern)
        ))
    };
}

async fn notes_of(id: i64) -> laravel::Result<Option<Conversation>> {
    Conversation::between(&user(id), &user(id)).await
}

#[laravel::test(app = common::create)]
async fn a_saved_message_is_copied_to_ones_notes(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut team = NewConversation::group([user(1), user(2)]).start().await?;
    let question = team.send(&user(1), "Where do we eat?").await?;
    let original = team
        .send(
            &user(2),
            OutgoingMessage::text("The noodle place")
                .kind("place")
                .data(json!({ "lat": 1.5 }))
                .reply_to(question.id)
                .mention(&user(1)),
        )
        .await?;
    assert!(original.saved_from.is_none());
    assert!(notes_of(1).await?.is_none());

    let copy = original.save_to_notes(&user(1)).await?;

    let notes = notes_of(1).await?.expect("notes were started");
    assert_eq!(copy.conversation_id, notes.id);
    assert_eq!(notes.last_message_id, Some(copy.id));
    let page = notes.messages_for(&user(1), MessagePage::latest(5)).await?;
    assert_eq!(page.len(), 1);
    let saved = &page[0];
    assert_eq!(saved.id, copy.id);
    assert!(saved.is_from(&user(1)));
    assert_eq!(saved.body, "The noodle place");
    assert_eq!(saved.kind, "place");
    assert_eq!(saved.data, Some(json!({ "lat": 1.5 })));
    assert_eq!(saved.reply_to_id, None);

    let from = saved.saved_from.as_ref().expect("it says where from");
    assert_eq!(from.conversation_id, team.id);
    assert_eq!(from.message_id, original.id);
    assert_eq!(from.sender(), user(2));
    assert_eq!(from.sent_at, original.created_at);

    // It isn't unread, and only the saver's own conversation hears of it.
    assert_eq!(notes.unread_count(&user(1)).await?, 0);
    let channel = format!("private-chat.conversations.{}.0", notes.id);
    broadcasts.assert_broadcasted_where::<MessageSent>(|b| {
        b.payload["message_id"] == copy.id && b.channels == [channel.clone()]
    });
    assert_eq!(
        team.messages_for(&user(2), MessagePage::latest(5))
            .await?
            .len(),
        2
    );
    assert!(notes_of(2).await?.is_none());

    // It is found like any other message.
    let search = MessageSearch::new("noodle").in_conversation(notes.id);
    assert_eq!(search_messages(&user(1), search).await?.len(), 1);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_copy_outlives_the_original(_app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(2)]).start().await?;
    let mut original = team.send(&user(2), "Gate code 4411").await?;
    let first = original.save_to_notes(&user(1)).await?;

    original.edit(&user(2), "Gate code 9000").await?;
    let second = original.save_to_notes(&user(1)).await?;
    original.unsend(&user(2)).await?;
    team.remove_participants(&[user(1)]).await?;

    let notes = notes_of(1).await?.unwrap();
    let page = notes.messages_for(&user(1), MessagePage::latest(5)).await?;
    let bodies: Vec<&str> = page.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["Gate code 9000", "Gate code 4411"]);
    assert_eq!([page[0].id, page[1].id], [second.id, first.id]);
    assert!(!page[0].is_edited());

    // Unsending the copy empties it, with where it came from.
    let mut copy = page.into_iter().next().unwrap();
    copy.unsend(&user(1)).await?;
    let stored = Message::find_or_fail(copy.id).await?;
    assert_eq!(stored.body, "");
    assert!(stored.saved_from.is_none());

    Ok(())
}

#[laravel::test(app = common::create)]
async fn only_messages_one_can_see_are_saved(_app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = team.send(&user(2), "Hello").await?;
    let hidden = team.send(&user(2), "Deleted by Alice").await?;

    assert_fails_with!(
        message.save_to_notes(&user(3)).await,
        ChatError::NotAParticipant(_)
    );

    hidden.delete_for(&user(1)).await?;
    assert_fails_with!(
        hidden.save_to_notes(&user(1)).await,
        ChatError::MessageNotFound
    );

    // Someone who joins later doesn't see what was said before.
    team.add_participants(&[user(4)]).await?;
    assert_fails_with!(
        message.save_to_notes(&user(4)).await,
        ChatError::MessageNotFound
    );

    // A message loaded before it was unsent doesn't bring its text back.
    let stale = message.clone();
    message.unsend(&user(2)).await?;
    assert_fails_with!(
        stale.save_to_notes(&user(1)).await,
        ChatError::MessageUnsent
    );

    // None of that started anyone's notes.
    for id in [1, 3, 4] {
        assert!(notes_of(id).await?.is_none());
    }

    Ok(())
}

#[laravel::test(app = common::create)]
async fn notes_are_not_saved_again(_app: Application) -> laravel::Result<()> {
    let mut notes = Conversation::find_or_start_direct(&user(1), &user(1)).await?;
    let note = notes.send(&user(1), "Book the flights").await?;

    assert_fails_with!(
        note.save_to_notes(&user(1)).await,
        ChatError::AlreadyInNotes
    );
    assert_eq!(inbox(&user(1), InboxOptions::default()).await?.len(), 1);

    // One's own messages elsewhere can be.
    let mut dm = NewConversation::direct(&user(1), &user(2)).start().await?;
    let mine = dm.send(&user(1), "Flights are booked").await?;
    let copy = mine.save_to_notes(&user(1)).await?;
    assert_eq!(copy.conversation_id, notes.id);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn files_are_copied_not_shared(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let mut team = NewConversation::group([user(1), user(2)]).start().await?;
    let mut original = team
        .send(
            &user(2),
            OutgoingMessage::text("")
                .kind("file")
                .attach(NewAttachment::bytes(png, "map.png"))
                .attach(
                    NewAttachment::bytes(b"hello".to_vec(), "plan.txt").mime_type("text/plain"),
                ),
        )
        .await?;

    let copy = original.save_to_notes(&user(1)).await?;
    let theirs = original.attachments().await?;
    original.unsend(&user(2)).await?;
    disk.assert_missing(&theirs[1].path).await;

    let files = copy.attachments().await?;
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].name, "map.png");
    assert!(files[0].is_image);
    assert!(files[0].path.ends_with(".png"));
    let directory = format!("chat/{}/", copy.conversation_id);
    assert!(files[0].path.starts_with(&directory));
    disk.assert_exists(&files[0].path).await;
    assert_eq!(files[1].name, "plan.txt");
    assert_eq!(files[1].mime_type.as_deref(), Some("text/plain"));
    assert_eq!(files[1].size, 5);
    assert_eq!(disk.get(&files[1].path).await?, "hello");

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_file_that_is_gone_leaves_no_half_copy(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let mut team = NewConversation::group([user(1), user(2)]).start().await?;
    let original = team
        .send(
            &user(2),
            OutgoingMessage::text("Two files")
                .attach(NewAttachment::bytes(b"one".to_vec(), "one.txt"))
                .attach(NewAttachment::bytes(b"two".to_vec(), "two.txt")),
        )
        .await?;
    disk.delete(&original.attachments().await?[1].path).await?;

    assert!(original.save_to_notes(&user(1)).await.is_err());

    let notes = notes_of(1).await?.unwrap();
    assert!(
        notes
            .messages_for(&user(1), MessagePage::latest(5))
            .await?
            .is_empty()
    );
    let copies: Vec<String> = disk
        .files(&format!("chat/{}", notes.id))
        .try_collect()
        .await?;
    assert!(copies.is_empty(), "left behind: {copies:?}");

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn copies_are_encrypted_too(_app: Application) -> laravel::Result<()> {
    let mut dm = NewConversation::direct(&user(1), &user(2)).start().await?;
    dm.send(&user(2), "The launch code is 1234").await?;
    // As a route loads it, with its body still encrypted.
    let loaded = Message::find_or_fail(dm.last_message_id.unwrap()).await?;

    let copy = loaded.save_to_notes(&user(1)).await?;

    assert_eq!(copy.body, "The launch code is 1234");
    let stored = Message::find_or_fail(copy.id).await?;
    assert!(stored.is_encrypted);
    assert!(!stored.body.contains("launch code"));

    Ok(())
}

#[laravel::test(app = create)]
async fn the_save_route_returns_the_copy(app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([ALICE, BOB]).start().await?;
    let message = team.send(&BOB, "The noodle place").await?;
    let url = format!(
        "/api/chat/conversations/{}/messages/{}/save",
        team.id, message.id
    );

    let saved = app.post(&url).acting_as(&ALICE).await;
    saved
        .assert_created()
        .assert_json_path("body", "The noodle place")
        .assert_json_path("sender_id", "1")
        .assert_json_path("saved_from.conversation_id", team.id)
        .assert_json_path("saved_from.message_id", message.id)
        .assert_json_path("saved_from.sender_type", "user")
        .assert_json_path("saved_from.sender_id", "2")
        .assert_json_path("saved_from_details.name", "Bob");
    let notes = saved.json()["conversation_id"].as_i64().unwrap();
    assert_ne!(notes, team.id);

    app.get(format!("/api/chat/conversations/{notes}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count(1)
        .assert_json_path("0.saved_from_details.name", "Bob");
    app.get(format!("/api/chat/conversations/{}/messages", team.id))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_path("0.saved_from", Value::Null)
        .assert_json_path("0.saved_from_details", Value::Null);

    // Strangers can't tell the conversation exists.
    app.post(&url).acting_as(&CAROL).await.assert_not_found();
    // A message from another conversation isn't found through this one.
    app.post(format!(
        "/api/chat/conversations/{notes}/messages/{}/save",
        message.id
    ))
    .acting_as(&ALICE)
    .await
    .assert_not_found();
    let note = saved.json()["id"].as_i64().unwrap();
    app.post(format!(
        "/api/chat/conversations/{notes}/messages/{note}/save"
    ))
    .acting_as(&ALICE)
    .await
    .assert_status(422);

    message.delete_for(&ALICE).await?;
    app.post(&url).acting_as(&ALICE).await.assert_not_found();

    Ok(())
}
