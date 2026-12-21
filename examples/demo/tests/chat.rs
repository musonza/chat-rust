use app::models::User;
use laravel::testing::prelude::*;
use musonza_chat::{Conversation, MessagePage, Messageable, ParticipantRef};

async fn seeded(app: &Application) -> laravel::Result<Vec<User>> {
    app.seed(app::seeders::database).await;
    User::query().order_by(User::id).get().await
}

#[laravel::test]
async fn guests_are_sent_to_sign_in(app: Application) {
    app.get("/chat").await.assert_redirect_to("/login");
}

#[laravel::test]
async fn the_sign_in_page_lists_the_demo_people(app: Application) -> laravel::Result<()> {
    seeded(&app).await?;

    let page = app.get("/login").await;
    page.assert_ok().assert_see("Alice Moyo").assert_see("Dan Sibanda");

    Ok(())
}

#[laravel::test]
async fn the_seeded_group_has_history_and_ada(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];

    let inbox = app.get("/api/chat/conversations").acting_as(alice).await;
    inbox.assert_ok();
    let entries = inbox.json();
    let team = entries
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["conversation"]["name"] == "Launch team")
        .expect("the Launch team group");
    let members: Vec<_> = team["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["details"]["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert!(members.contains(&"Ada".to_owned()));
    assert!(members.contains(&"Bob Ncube".to_owned()));

    Ok(())
}

#[laravel::test]
async fn ada_streams_her_reply_and_saves_it(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let alice = &users[0];
    let broadcasts = laravel::broadcast::fake();

    let started = app.post("/demo/ada").acting_as(alice).await;
    started.assert_ok();
    let id = started.json()["id"].as_i64().unwrap();

    app.post(format!("/api/chat/conversations/{id}/messages"))
        .acting_as(alice)
        .json(json!({ "body": "hello" }))
        .await
        .assert_created();

    assert_eq!(broadcasts.broadcast_named("BotReplyStarted").len(), 1);
    assert!(!broadcasts.broadcast_named("BotReplyDelta").is_empty());

    let conversation = Conversation::find_or_fail(id).await?;
    let page = conversation.messages_for(alice, MessagePage::latest(5)).await?;
    assert_eq!(page[0].sender(), ParticipantRef::new("bot", 1));
    assert!(page[0].body.starts_with("Hello! I'm Ada"));
    assert!(conversation.has_participant(&alice.participant_ref()).await?);

    Ok(())
}
