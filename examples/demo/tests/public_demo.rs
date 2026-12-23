use app::models::User;
use laravel::http::client::Attachment as Upload;
use laravel::storage;
use laravel::testing::prelude::*;
use musonza_chat::Attachment;

fn public() -> Application {
    app::testing::configure()
        .with_env("DEMO_PUBLIC", "true")
        .with_env("DEMO_MESSAGES_PER_MINUTE", "3")
        .with_env("DEMO_TYPING_PER_MINUTE", "2")
        .create()
}

async fn seeded(app: &Application) -> laravel::Result<Vec<User>> {
    app.seed(app::seeders::database).await;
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

#[laravel::test(app = public)]
async fn uploads_are_refused_and_never_stored(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let users = seeded(&app).await?;
    let team = team_id(&app, &users[0]).await;
    let stored = Attachment::query().count().await?;

    app.post(format!("/api/chat/conversations/{team}/messages"))
        .acting_as(&users[0])
        .header("Accept", "application/json")
        .attach("files[]", Upload::from_data(b"not really a png".to_vec(), "photo.png"))
        .form([("body", "look")])
        .await
        .assert_status(422)
        .assert_see("Real uploads are off in the public demo");

    assert_eq!(Attachment::query().count().await?, stored);

    Ok(())
}

#[laravel::test(app = public)]
async fn a_placeholder_upload_is_a_message_with_file_details(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let team = team_id(&app, &users[0]).await;

    app.post(format!("/api/chat/conversations/{team}/messages"))
        .acting_as(&users[0])
        .json(json!({
            "body": "Shared shit.png",
            "type": "image",
            "data": { "demo_upload": { "auto_body": true, "files": [
                { "name": "shit.png", "size": 2048, "is_image": true },
            ] } },
        }))
        .await
        .assert_created()
        .assert_json_path("type", "image")
        .assert_json_path("body", "Shared s***.png")
        .assert_json_path("data.demo_upload.files.0.name", "s***.png")
        .assert_json_path("attachments", json!([]));

    Ok(())
}

#[laravel::test(app = public)]
async fn profanity_is_masked_in_messages_and_edits(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let team = team_id(&app, &users[0]).await;
    let messages = format!("/api/chat/conversations/{team}/messages");

    let sent = app
        .post(&messages)
        .acting_as(&users[0])
        .json(json!({ "body": "what the fuck, Café?" }))
        .await;
    sent.assert_created().assert_json_path("body", "what the f***, Cafe?");
    let id = sent.json()["id"].as_i64().unwrap();

    app.patch(format!("{messages}/{id}"))
        .acting_as(&users[0])
        .json(json!({ "body": "Café looks great" }))
        .await
        .assert_ok()
        .assert_json_path("body", "Café looks great");

    Ok(())
}

#[laravel::test(app = public)]
async fn sending_is_rate_limited_per_person(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let team = team_id(&app, &users[0]).await;
    let messages = format!("/api/chat/conversations/{team}/messages");

    for n in 0..3 {
        app.post(&messages)
            .acting_as(&users[0])
            .json(json!({ "body": format!("hello {n}") }))
            .await
            .assert_created();
    }
    app.post(&messages)
        .acting_as(&users[0])
        .json(json!({ "body": "one too many" }))
        .await
        .assert_status(429);

    // Saving a message to one's notes writes one too.
    let sent = app.get(&messages).acting_as(&users[0]).await.json()[0]["id"].clone();
    app.post(format!("{messages}/{sent}/save"))
        .acting_as(&users[0])
        .await
        .assert_status(429);

    // Someone else has their own allowance.
    app.post(&messages)
        .acting_as(&users[1])
        .json(json!({ "body": "hi" }))
        .await
        .assert_created();

    Ok(())
}

#[laravel::test(app = public)]
async fn typing_is_rate_limited_per_person(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let team = team_id(&app, &users[0]).await;
    let typing = format!("/api/chat/conversations/{team}/typing");

    for _ in 0..2 {
        app.post(&typing)
            .acting_as(&users[0])
            .json(json!({ "typing": true }))
            .await
            .assert_successful();
    }
    app.post(&typing)
        .acting_as(&users[0])
        .json(json!({ "typing": true }))
        .await
        .assert_status(429);

    Ok(())
}

#[laravel::test]
async fn a_local_demo_keeps_real_uploads_and_words(app: Application) -> laravel::Result<()> {
    storage::fake("local")?;
    let users = seeded(&app).await?;
    let team = team_id(&app, &users[0]).await;

    app.post(format!("/api/chat/conversations/{team}/messages"))
        .acting_as(&users[0])
        .json(json!({ "body": "what the fuck" }))
        .await
        .assert_created()
        .assert_json_path("body", "what the fuck");

    Ok(())
}

#[laravel::test]
async fn hosting_needs_the_public_guards() {
    for (env, public, starts) in [
        ("production", "false", false),
        ("staging", "false", false),
        ("Local", "false", false),
        ("production", "true", true),
        ("local", "false", true),
    ] {
        // Not `app::testing`, whose `refresh_database` runs only in `testing`.
        let app = app::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([
                ("APP_ENV", env),
                ("CACHE_STORE", "memory"),
                ("DATABASE_URL", "sqlite::memory:"),
                ("DEMO_PUBLIC", public),
            ])
            .create();

        let booted = app.boot().await;

        assert_eq!(booted.is_ok(), starts, "APP_ENV={env} DEMO_PUBLIC={public}");
        if let Err(error) = booted {
            assert!(format!("{error:#}").contains("unless DEMO_PUBLIC=true"), "{error:#}");
        }
    }
}
