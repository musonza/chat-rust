//! The routes the app in `examples/mobile` uses.

use app::models::{Device, User};
use laravel::testing::prelude::*;
use serde_json::Value;

async fn seeded(app: &Application) {
    app.seed(app::seeders::database).await;
}

async fn sign_in(app: &Application, email: &str) -> String {
    let answer = app
        .post("/api/mobile/devices")
        .json(json!({ "email": email, "password": "password", "device_name": "A phone" }))
        .await
        .assert_ok()
        .json();
    answer["token"].as_str().unwrap().to_owned()
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[laravel::test(app = app::testing::create)]
async fn a_token_signs_in_until_it_is_given_up(app: Application) -> laravel::Result<()> {
    seeded(&app).await;
    let token = sign_in(&app, "alice@example.com").await;

    let inbox: Value = app
        .get("/api/mobile/chat/conversations")
        .header("Authorization", bearer(&token))
        .await
        .assert_ok()
        .json();
    assert!(!inbox.as_array().unwrap().is_empty());
    assert!(
        Device::query()
            .filter(Device::token_hash.eq(&token))
            .first()
            .await?
            .is_none()
    );

    app.delete("/api/mobile/devices/current")
        .header("Authorization", bearer(&token))
        .await
        .assert_no_content();
    app.get("/api/mobile/chat/conversations")
        .header("Accept", "application/json")
        .header("Authorization", bearer(&token))
        .await
        .assert_status(401);

    Ok(())
}

#[laravel::test(app = app::testing::create)]
async fn guessing_one_password_does_not_lock_out_others(app: Application) -> laravel::Result<()> {
    seeded(&app).await;
    let guess = json!({ "email": "Alice@example.com", "password": "guess", "device_name": "A phone" });

    for _ in 0..5 {
        app.post("/api/mobile/devices")
            .json(guess.clone())
            .await
            .assert_status(422);
    }
    app.post("/api/mobile/devices").json(guess).await.assert_status(429);

    // Bob is behind the same address.
    sign_in(&app, "bob@example.com").await;

    Ok(())
}

/// Channels are only authorized on a connection that signs, which the tests'
/// `discard` doesn't. Nothing is sent to Reverb here.
fn with_reverb() -> Application {
    app::testing::configure()
        .with_envs([
            ("BROADCAST_CONNECTION", "reverb"),
            ("CHAT_BROADCAST", "false"),
            ("REVERB_APP_ID", "app"),
            ("REVERB_APP_KEY", "key"),
            ("REVERB_APP_SECRET", "secret"),
        ])
        .create()
}

#[laravel::test(app = with_reverb)]
async fn a_token_authorizes_only_its_own_channels(app: Application) -> laravel::Result<()> {
    seeded(&app).await;
    let token = sign_in(&app, "alice@example.com").await;

    for (channel, status) in [
        ("private-chat.participants.user.1", 200),
        ("private-chat.participants.user.2", 403),
    ] {
        app.post("/api/mobile/broadcasting/auth")
            .header("Accept", "application/json")
            .header("Authorization", bearer(&token))
            .json(json!({ "socket_id": "1.2", "channel_name": channel }))
            .await
            .assert_status(status);
    }

    Ok(())
}

#[laravel::test(app = app::testing::create)]
async fn a_phone_takes_its_push_id_to_the_next_person(app: Application) -> laravel::Result<()> {
    seeded(&app).await;

    for email in ["alice@example.com", "bob@example.com"] {
        let token = sign_in(&app, email).await;
        app.put("/api/mobile/devices/current")
            .header("Authorization", bearer(&token))
            .json(json!({ "push_id": "the-phone" }))
            .await
            .assert_no_content();
    }

    let device = Device::query().filter(Device::push_id.eq("the-phone")).sole().await?;
    let bob = User::query().filter(User::email.eq("bob@example.com")).sole().await?;
    assert_eq!(device.user_id, bob.id);

    Ok(())
}
