use app::models::{SentEmail, User};
use laravel::http::client::Attachment as Upload;
use laravel::storage;
use laravel::testing::prelude::*;

/// A one-pixel PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d,
    0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// The seeded people, with an empty mailbox: the `sync` test queue sends
/// the seed's own unread emails straight away.
async fn seeded(app: &Application) -> laravel::Result<Vec<User>> {
    app.seed(app::seeders::database).await;
    SentEmail::query().delete().await?;
    User::query().order_by(User::id).get().await
}

async fn team_id(app: &Application, user: &User) -> i64 {
    let inbox = app.get("/api/chat/conversations").acting_as(user).await.json();
    inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["conversation"]["name"] == "Launch team")
        .expect("the Launch team group")["conversation"]["id"]
        .as_i64()
        .unwrap()
}

#[laravel::test]
async fn unread_messages_land_in_the_mailbox(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let (alice, bob) = (&users[0], &users[1]);

    let started = app
        .post("/api/chat/conversations")
        .acting_as(alice)
        .json(json!({ "participant_ids": [bob.id], "direct": true }))
        .await;
    let id = started.json()["id"].as_i64().unwrap();

    // The test queue is `sync`, which runs the notification job at once.
    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(alice)
        .json(json!({ "body": "Are you coming tonight?" }))
        .await
        .assert_created();

    let emails = SentEmail::query().filter(SentEmail::user_id.eq(bob.id)).get().await?;
    assert_eq!(emails.len(), 1);
    assert!(emails[0].subject.contains("Alice Moyo"), "{}", emails[0].subject);
    assert!(emails[0].body.contains("Alice Moyo: Are you coming tonight?"));

    app.get("/mailbox")
        .acting_as(bob)
        .await
        .assert_ok()
        .assert_see("Are you coming tonight?");

    Ok(())
}

#[laravel::test]
async fn muted_conversations_only_email_about_mentions(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let (alice, bob) = (&users[0], &users[1]);
    let team = team_id(&app, alice).await;
    let base = format!("/api/chat/conversations/{team}");

    app.put(format!("{base}/mute"))
        .acting_as(bob)
        .json(json!({}))
        .await
        .assert_ok();

    app.post(format!("{base}/messages"))
        .acting_as(alice)
        .json(json!({ "body": "Standup moved to 10" }))
        .await
        .assert_created();
    let count = || async { SentEmail::query().filter(SentEmail::user_id.eq(bob.id)).count().await };
    assert_eq!(count().await?, 0);

    app.post(format!("{base}/messages"))
        .acting_as(alice)
        .json(json!({ "body": "@Bob can you run it?", "mentions": [bob.id] }))
        .await
        .assert_created();
    assert_eq!(count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn files_and_mentions_go_up_together(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let users = seeded(&app).await?;
    let (alice, bob) = (&users[0], &users[1]);
    let team = team_id(&app, alice).await;

    let sent = app
        .post(format!("/api/chat/conversations/{team}/messages"))
        .acting_as(alice)
        .attach("files[]", Upload::from_data(PNG.to_vec(), "mockup.png"))
        .form([("body", "@Bob new mockup"), ("mentions[]", &bob.id.to_string())])
        .await;
    sent.assert_created()
        .assert_json_path("type", "image")
        .assert_json_path("attachments.0.name", "mockup.png")
        .assert_json_path("mentions.0.id", bob.id.to_string());

    let mentions = app.get("/api/chat/mentions").acting_as(bob).await.json();
    assert!(
        mentions
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["body"] == "@Bob new mockup")
    );

    Ok(())
}

#[laravel::test]
async fn the_seeded_group_shows_a_thread_and_a_pin(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];
    let team = team_id(&app, alice).await;
    let base = format!("/api/chat/conversations/{team}");

    let pins = app.get(format!("{base}/pins")).acting_as(alice).await.json();
    assert_eq!(pins[0]["body"], "Morning all! The chat demo is live.");

    let messages = app.get(format!("{base}/messages")).acting_as(alice).await.json();
    let question = messages
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["body"] == "Nice. Can I edit messages now?")
        .unwrap();
    assert_eq!(question["reply_count"], 2);

    let inbox = app.get("/api/chat/conversations").acting_as(alice).await.json();
    let entry = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["conversation"]["id"] == team)
        .unwrap();
    assert_eq!(entry["unread_mention_count"], 1);

    Ok(())
}

#[laravel::test]
async fn a_message_can_be_saved_to_ones_notes(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let (alice, bob) = (&users[0], &users[1]);
    let team = team_id(&app, alice).await;

    let sent = app
        .post(format!("/api/chat/conversations/{team}/messages"))
        .acting_as(bob)
        .json(json!({ "body": "The venue is booked" }))
        .await;
    let id = &sent.json()["id"];

    app.post(format!("/api/chat/conversations/{team}/messages/{id}/save"))
        .acting_as(alice)
        .await
        .assert_created()
        .assert_json_path("body", "The venue is booked")
        .assert_json_path("saved_from_details.name", "Bob Ncube");

    Ok(())
}
