mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast;
use laravel::testing::prelude::*;
use musonza_chat::events::ParticipantsMentioned;
use musonza_chat::{
    InboxOptions, MessagePage, Messageable, NewConversation, OutgoingMessage, inbox, mentions_of,
};
use serde_json::json;

fn create() -> Application {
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
        .create()
}

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };
const CAROL: User = User { id: 3 };

#[laravel::test(app = create)]
async fn only_members_other_than_the_sender_are_mentioned(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;

    let message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("@bob @carol @alice @stranger")
                .mention(&user(2))
                .mentions([user(3), user(2), user(1), user(99)]),
        )
        .await?;

    assert_eq!(message.mentions().await?, [user(2), user(3)]);

    broadcasts.assert_broadcasted_times::<ParticipantsMentioned>(1);
    broadcasts.assert_broadcasted_where::<ParticipantsMentioned>(|b| {
        b.channels
            == [
                "private-chat.participants.user.2".to_owned(),
                "private-chat.participants.user.3".to_owned(),
            ]
            && b.payload["message_id"] == message.id
    });

    // A message with no mentions broadcasts nothing extra.
    conversation.send(&user(1), "Thanks").await?;
    broadcasts.assert_broadcasted_times::<ParticipantsMentioned>(1);

    Ok(())
}

#[laravel::test(app = create)]
async fn unread_mentions_are_counted(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    conversation
        .send(&user(1), OutgoingMessage::text("@bob").mention(&user(2)))
        .await?;
    conversation.send(&user(1), "Plain").await?;
    let mut unsent = conversation
        .send(
            &user(3),
            OutgoingMessage::text("@bob again").mention(&user(2)),
        )
        .await?;

    assert_eq!(conversation.unread_mention_count(&user(2)).await?, 2);
    assert_eq!(conversation.unread_mention_count(&user(3)).await?, 0);

    // Unsending removes the mention.
    unsent.unsend(&user(3)).await?;
    assert!(unsent.mentions().await?.is_empty());
    assert_eq!(conversation.unread_mention_count(&user(2)).await?, 1);

    let entries = inbox(&user(2), InboxOptions::default()).await?;
    assert_eq!(entries[0].unread_count, 2);
    assert_eq!(entries[0].unread_mention_count, 1);

    conversation.mark_read(&user(2)).await?;
    assert_eq!(conversation.unread_mention_count(&user(2)).await?, 0);
    let entries = inbox(&user(2), InboxOptions::default()).await?;
    assert_eq!(entries[0].unread_mention_count, 0);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_mentions_feed_spans_conversations(_app: Application) -> laravel::Result<()> {
    let mut first = NewConversation::group([user(1), user(2)]).start().await?;
    let mut second = NewConversation::group([user(2), user(3)]).start().await?;

    let a = first
        .send(&user(1), OutgoingMessage::text("one").mention(&user(2)))
        .await?;
    let b = second
        .send(&user(3), OutgoingMessage::text("two").mention(&user(2)))
        .await?;
    let c = first
        .send(&user(1), OutgoingMessage::text("three").mention(&user(2)))
        .await?;

    let ids = |messages: Vec<musonza_chat::Message>| -> Vec<i64> {
        messages.iter().map(|m| m.id).collect()
    };

    assert_eq!(
        ids(mentions_of(&user(2), MessagePage::latest(10)).await?),
        [c.id, b.id, a.id]
    );
    assert_eq!(
        ids(mentions_of(&user(2), MessagePage::before(c.id, 1)).await?),
        [b.id]
    );

    // Deleted for Bob, or in a conversation he left: gone from his feed.
    a.delete_for(&user(2)).await?;
    second.remove_participants(&[user(2)]).await?;
    assert_eq!(
        ids(mentions_of(&user(2), MessagePage::latest(10)).await?),
        [c.id]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn mentions_work_through_the_api(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([
        ALICE.participant_ref(),
        BOB.participant_ref(),
        CAROL.participant_ref(),
    ])
    .start()
    .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    let sent = app
        .post(format!("{base}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "@bob look", "mentions": [2, 42] }))
        .await;
    sent.assert_created()
        .assert_json_count_at("mentions", 1)
        .assert_json_path("mentions.0", json!({ "kind": "user", "id": "2" }));
    let message_id = sent.json()["id"].as_i64().unwrap();

    app.get(format!("{base}/messages"))
        .acting_as(&CAROL)
        .await
        .assert_json_path("0.mentions.0.id", "2");

    app.get("/api/chat/mentions")
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json_count_at("", 1)
        .assert_json_path("0.id", message_id);

    app.get("/api/chat/conversations")
        .acting_as(&BOB)
        .await
        .assert_json_path("0.unread_mention_count", 1);

    app.get("/api/chat/mentions")
        .acting_as(&CAROL)
        .await
        .assert_json_count_at("", 0);

    Ok(())
}
