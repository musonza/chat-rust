mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast;
use laravel::http::client::Attachment as Upload;
use laravel::storage;
use laravel::testing::prelude::*;
use musonza_chat::events::MessageSent;
use musonza_chat::{
    Attachment, ChatError, MessagePage, Messageable, NewAttachment, NewConversation,
    OutgoingMessage,
};
use serde_json::json;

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

fn create() -> Application {
    configure().create()
}

fn small_limit() -> Application {
    configure().with_env("CHAT_ATTACHMENT_MAX_KB", "1").create()
}

fn public_disk() -> Application {
    configure()
        .with_env("CHAT_ATTACHMENTS_DISK", "public")
        .create()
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
const CAROL: User = User { id: 3 };

const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

/// The path and query of an absolute URL, for requesting it from the test app.
fn local(url: &str) -> String {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    after_scheme[after_scheme.find('/').unwrap_or(after_scheme.len())..].to_owned()
}

#[laravel::test(app = create)]
async fn files_are_stored_with_the_message(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    let message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("")
                .kind("image")
                .attach(NewAttachment::bytes(PNG.to_vec(), "dot.png"))
                .attach(
                    NewAttachment::bytes(b"hello".to_vec(), "../notes.txt").mime_type("text/plain"),
                ),
        )
        .await?;

    let files = message.attachments().await?;
    assert_eq!(files.len(), 2);

    assert_eq!(files[0].name, "dot.png");
    assert!(files[0].is_image);
    assert_eq!(files[0].mime_type.as_deref(), Some("image/png"));
    assert!(
        files[0]
            .path
            .starts_with(&format!("chat/{}/", conversation.id))
    );
    assert!(files[0].path.ends_with(".png"));
    disk.assert_exists(&files[0].path).await;

    assert_eq!(files[1].name, "notes.txt");
    assert!(!files[1].is_image);
    assert_eq!(files[1].size, 5);
    assert_eq!(disk.get(&files[1].path).await?, "hello");

    // The live event names the files, without paths or links.
    let channel = format!("private-chat.conversations.{}.0", conversation.id);
    broadcasts.assert_broadcasted_where::<MessageSent>(|b| {
        b.channels == [channel.clone()]
            && b.payload["attachments"][0]["name"] == "dot.png"
            && b.payload["attachments"][1]["name"] == "notes.txt"
            && b.payload["attachments"][0].get("path").is_none()
            && b.payload["attachments"][0].get("url").is_none()
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn a_message_can_be_only_files_but_not_nothing(_app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    assert!(fails_with!(
        conversation.send(&user(1), "  ").await,
        ChatError::EmptyMessage
    ));

    let message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("").attach(NewAttachment::bytes(PNG.to_vec(), "a.png")),
        )
        .await?;
    assert_eq!(message.body, "");

    Ok(())
}

#[laravel::test(app = small_limit)]
async fn limits_are_checked_before_anything_is_written(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    assert!(fails_with!(
        conversation
            .send(
                &user(1),
                OutgoingMessage::text("big")
                    .attach(NewAttachment::bytes(vec![0u8; 2048], "big.bin")),
            )
            .await,
        ChatError::AttachmentTooLarge(1)
    ));

    let mut many = OutgoingMessage::text("many");
    for i in 0..11 {
        many = many.attach(NewAttachment::bytes(b"x".to_vec(), format!("{i}.txt")));
    }
    assert!(fails_with!(
        conversation.send(&user(1), many).await,
        ChatError::TooManyAttachments(10)
    ));

    assert!(!disk.directory_exists("chat").await?);

    Ok(())
}

#[laravel::test(app = create)]
async fn refused_sends_write_no_files(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut elsewhere = NewConversation::group([user(3), user(4)]).start().await?;
    let other = elsewhere.send(&user(3), "Hi").await?;

    // An outsider is refused before any file is written.
    assert!(fails_with!(
        conversation
            .send(
                &user(9),
                OutgoingMessage::text("x").attach(NewAttachment::bytes(PNG.to_vec(), "a.png")),
            )
            .await,
        ChatError::NotAParticipant(_)
    ));
    // So is a bad reply target.
    assert!(fails_with!(
        conversation
            .send(
                &user(1),
                OutgoingMessage::text("x")
                    .reply_to(other.id)
                    .attach(NewAttachment::bytes(PNG.to_vec(), "a.png")),
            )
            .await,
        ChatError::InvalidReplyTarget
    ));

    assert!(!disk.directory_exists("chat").await?);

    Ok(())
}

#[laravel::test(app = create)]
async fn unsending_deletes_the_files(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("pic").attach(NewAttachment::bytes(PNG.to_vec(), "a.png")),
        )
        .await?;
    let path = message.attachments().await?[0].path.clone();
    disk.assert_exists(&path).await;

    message.unsend(&user(1)).await?;

    assert!(message.attachments().await?.is_empty());
    disk.assert_missing(&path).await;

    Ok(())
}

#[laravel::test(app = create)]
async fn links_are_signed_and_images_open_inline(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("files")
                .attach(NewAttachment::bytes(PNG.to_vec(), "dot.png"))
                .attach(
                    NewAttachment::bytes(b"<script>alert(1)</script>".to_vec(), "page.html")
                        .mime_type("text/html"),
                ),
        )
        .await?;
    let files = message.attachments().await?;

    let image_url = files[0].url().await?;
    assert!(image_url.contains("signature="), "{image_url}");
    let image = app.get(local(&image_url)).await;
    image.assert_ok();
    assert_eq!(image.header("content-type"), Some("image/png"));
    assert!(
        image
            .header("content-disposition")
            .is_some_and(|d| d.starts_with("inline"))
    );
    assert_eq!(image.bytes().as_ref(), PNG);

    // Anything else downloads, so an uploaded page can't run on the app's domain.
    let page = app.get(local(&files[1].url().await?)).await;
    page.assert_ok();
    assert_eq!(
        page.header("content-type"),
        Some("application/octet-stream")
    );
    assert!(
        page.header("content-disposition")
            .is_some_and(|d| d.starts_with("attachment"))
    );

    // A tampered link is refused.
    let tampered = local(&image_url).replace("signature=", "signature=0");
    assert!(app.get(tampered).await.status().is_client_error());

    Ok(())
}

#[laravel::test(app = public_disk)]
async fn the_disk_comes_from_the_config(_app: Application) -> laravel::Result<()> {
    let public = storage::fake("public")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("x").attach(NewAttachment::bytes(b"hi".to_vec(), "hi.txt")),
        )
        .await?;

    let file = &message.attachments().await?[0];
    assert_eq!(file.disk, "public");
    public.assert_exists(&file.path).await;

    Ok(())
}

#[laravel::test(app = create)]
async fn the_send_route_takes_uploads(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    let sent = app
        .post(format!("{base}/messages"))
        .acting_as(&ALICE)
        .attach("files[]", Upload::from_data(PNG.to_vec(), "dot.png"))
        .attach(
            "files[]",
            Upload::from_data(b"%PDF-1.4 hi".to_vec(), "report.pdf"),
        )
        .form([("body", "Two files")])
        .await;
    sent.assert_created()
        .assert_json(json!({ "body": "Two files", "type": "file" }))
        .assert_json_count_at("attachments", 2)
        .assert_json_path("attachments.0.name", "dot.png")
        .assert_json_path("attachments.0.is_image", true)
        .assert_json_path("attachments.1.name", "report.pdf");
    let body = sent.json();
    assert!(
        body["attachments"][0]["url"]
            .as_str()
            .is_some_and(|u| u.contains("signature="))
    );
    assert!(body["attachments"][0].get("path").is_none());
    let message_id = body["id"].as_i64().expect("an id");
    let attachment_id = body["attachments"][0]["id"].as_i64().expect("an id");

    // Only images, and no type given, make an image message.
    app.post(format!("{base}/messages"))
        .acting_as(&BOB)
        .attach("files[]", Upload::from_data(PNG.to_vec(), "only.png"))
        .await
        .assert_created()
        .assert_json(json!({ "body": "", "type": "image" }));

    // So does an empty body field, as a form sends one. `data` has a field
    // for each key.
    app.post(format!("{base}/messages"))
        .acting_as(&BOB)
        .attach("files[]", Upload::from_data(PNG.to_vec(), "again.png"))
        .form([("body", ""), ("data[client_id]", "abc")])
        .await
        .assert_created()
        .assert_json(json!({ "body": "", "type": "image", "data": { "client_id": "abc" } }));

    // The listing carries fresh links.
    app.get(format!("{base}/messages"))
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json_count_at("2.attachments", 2);

    // Members can download through the app.
    let download = app
        .get(format!(
            "{base}/messages/{message_id}/attachments/{attachment_id}"
        ))
        .acting_as(&BOB)
        .await;
    download.assert_ok();
    assert_eq!(download.bytes().as_ref(), PNG);

    // Outsiders can't.
    app.get(format!(
        "{base}/messages/{message_id}/attachments/{attachment_id}"
    ))
    .acting_as(&CAROL)
    .await
    .assert_status(404);

    Ok(())
}

#[laravel::test(app = create)]
async fn new_members_cant_download_earlier_files(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let mut conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let message = conversation
        .send(
            &ALICE,
            OutgoingMessage::text("old").attach(NewAttachment::bytes(PNG.to_vec(), "a.png")),
        )
        .await?;
    let attachment = message.attachments().await?.remove(0);
    conversation
        .add_participants(&[CAROL.participant_ref()])
        .await?;

    app.get(format!(
        "/api/chat/conversations/{}/messages/{}/attachments/{}",
        conversation.id, message.id, attachment.id
    ))
    .acting_as(&CAROL)
    .await
    .assert_status(404);

    let seen = conversation
        .messages_for(&CAROL, MessagePage::latest(10))
        .await?;
    assert!(seen.is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn attachments_load_for_a_page_at_once(_app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let a = conversation
        .send(
            &user(1),
            OutgoingMessage::text("a").attach(NewAttachment::bytes(PNG.to_vec(), "a.png")),
        )
        .await?;
    let b = conversation.send(&user(1), "b").await?;

    let map = Attachment::for_messages(&[a.id, b.id]).await?;
    assert_eq!(map[&a.id].len(), 1);
    assert!(!map.contains_key(&b.id));

    Ok(())
}
