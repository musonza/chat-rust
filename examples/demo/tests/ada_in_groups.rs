use app::models::User;
use laravel::testing::prelude::*;
use musonza_chat::{Conversation, MessagePage, ParticipantRef};

async fn seeded(app: &Application) -> laravel::Result<Vec<User>> {
    app.seed(app::seeders::database).await;
    User::query().order_by(User::id).get().await
}

fn ada() -> serde_json::Value {
    json!({ "kind": "bot", "id": "1" })
}

/// Starts a group as `user`, its admin, and returns its id.
async fn start_group(app: &Application, user: &User, others: serde_json::Value) -> i64 {
    let started = app
        .post("/api/chat/conversations")
        .acting_as(user)
        .json(json!({ "participant_ids": others }))
        .await;
    started.assert_created();
    started.json()["id"].as_i64().unwrap()
}

/// Sends `body` as `user`, and returns the latest message once Ada has had
/// her turn (the test queue is `sync`).
async fn latest_after(
    app: &Application,
    user: &User,
    id: i64,
    body: &str,
) -> laravel::Result<(ParticipantRef, String)> {
    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(user)
        .json(json!({ "body": body }))
        .await
        .assert_created();

    let conversation = Conversation::find_or_fail(id).await?;
    let page = conversation.messages_for(user, MessagePage::latest(1)).await?;
    Ok((page[0].sender(), page[0].body.clone()))
}

#[laravel::test]
async fn a_group_can_start_with_ada_in_it(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let (alice, bob) = (&users[0], &users[1]);

    let id = start_group(
        &app,
        alice,
        json!([{ "kind": "user", "id": bob.id.to_string() }, ada()]),
    )
    .await;

    let (_, body) = latest_after(&app, bob, id, "Anyone here?").await?;
    assert_eq!(body, "Anyone here?");
    let (sender, body) = latest_after(&app, bob, id, "@ada hello").await?;
    assert_eq!(sender, ParticipantRef::new("bot", 1));
    assert!(body.starts_with("Hello! I'm Ada"), "{body}");

    Ok(())
}

#[laravel::test]
async fn admins_add_ada_to_a_group_and_remove_her(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let (alice, bob, carol) = (&users[0], &users[1], &users[2]);
    let id = start_group(&app, alice, json!([bob.id, carol.id])).await;
    let members = format!("/api/chat/conversations/{id}/participants");
    latest_after(&app, alice, id, "Before Ada").await?;

    app.post(&members)
        .acting_as(bob)
        .json(json!({ "participant_ids": [ada()] }))
        .await
        .assert_forbidden();
    app.post(&members)
        .acting_as(alice)
        .json(json!({ "participant_ids": [ada()] }))
        .await
        .assert_ok()
        .assert_json_path("participant_count", 4);

    // Her history starts when she joins.
    let (sender, body) = latest_after(&app, bob, id, "@ada hello").await?;
    assert_eq!(sender, ParticipantRef::new("bot", 1));
    assert!(body.contains("You've sent 0 messages before this one"), "{body}");

    app.delete(format!("{members}/1?kind=bot"))
        .acting_as(alice)
        .await
        .assert_no_content();
    let (_, body) = latest_after(&app, bob, id, "@ada still there?").await?;
    assert_eq!(body, "@ada still there?");

    Ok(())
}

#[laravel::test]
async fn only_bots_that_exist_can_be_added(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;

    app.post("/api/chat/conversations")
        .acting_as(&users[0])
        .json(json!({ "participant_ids": [users[1].id, { "kind": "bot", "id": "2" }] }))
        .await
        .assert_unprocessable();

    Ok(())
}
