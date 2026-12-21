mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::testing::prelude::*;
use musonza_chat::{
    ChatError, Message, MessagePage, Messageable, NewConversation, OutgoingMessage,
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

fn encrypting() -> Application {
    common::configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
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

#[laravel::test(app = create)]
async fn a_reply_points_at_its_message(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let question = conversation.send(&user(1), "Lunch?").await?;
    assert!(!question.is_reply());

    let answer = conversation
        .send(&user(2), OutgoingMessage::text("Yes").reply_to(question.id))
        .await?;
    assert_eq!(answer.reply_to_id, Some(question.id));
    assert!(answer.is_reply());

    // Replies stay in the timeline too.
    let timeline = conversation
        .messages_for(&user(1), MessagePage::latest(10))
        .await?;
    assert_eq!(timeline.len(), 2);
    assert_eq!(question.reply_count().await?, 1);

    Ok(())
}

#[laravel::test(app = create)]
async fn replies_must_stay_in_the_conversation(_app: Application) -> laravel::Result<()> {
    let mut ours = NewConversation::group([user(1), user(2)]).start().await?;
    let mut theirs = NewConversation::group([user(3), user(4)]).start().await?;
    let elsewhere = theirs.send(&user(3), "Secret").await?;

    assert!(fails_with!(
        ours.send(&user(1), OutgoingMessage::text("Hi").reply_to(elsewhere.id))
            .await,
        ChatError::InvalidReplyTarget
    ));
    assert!(fails_with!(
        ours.send(&user(1), OutgoingMessage::text("Hi").reply_to(999_999))
            .await,
        ChatError::InvalidReplyTarget
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn hidden_and_unsent_messages_cant_be_replied_to(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let before = conversation.send(&user(1), "Before Carol").await?;
    conversation.add_participants(&[user(3)]).await?;

    // Carol joined after it, so she can't see it, or reply to it.
    assert!(fails_with!(
        conversation
            .send(&user(3), OutgoingMessage::text("?").reply_to(before.id))
            .await,
        ChatError::InvalidReplyTarget
    ));

    let mut oops = conversation.send(&user(1), "Oops").await?;
    oops.unsend(&user(1)).await?;
    assert!(fails_with!(
        conversation
            .send(&user(2), OutgoingMessage::text("?").reply_to(oops.id))
            .await,
        ChatError::MessageUnsent
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn reply_counts_leave_out_unsent_replies(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let first = conversation.send(&user(1), "One").await?;
    let second = conversation.send(&user(1), "Two").await?;

    conversation
        .send(&user(2), OutgoingMessage::text("a").reply_to(first.id))
        .await?;
    let mut b = conversation
        .send(&user(2), OutgoingMessage::text("b").reply_to(first.id))
        .await?;
    conversation
        .send(&user(1), OutgoingMessage::text("c").reply_to(second.id))
        .await?;
    b.unsend(&user(2)).await?;

    let counts = Message::reply_counts(&[first.id, second.id]).await?;
    assert_eq!(counts.get(&first.id), Some(&1));
    assert_eq!(counts.get(&second.id), Some(&1));
    assert!(Message::reply_counts(&[]).await?.is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn a_thread_pages_newest_first(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let root = conversation.send(&user(1), "Root").await?;
    conversation.send(&user(1), "Not in the thread").await?;

    for body in ["r1", "r2", "r3"] {
        conversation
            .send(&user(2), OutgoingMessage::text(body).reply_to(root.id))
            .await?;
    }

    let page = conversation
        .replies_for(&user(1), root.id, MessagePage::latest(2))
        .await?;
    let bodies: Vec<_> = page.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["r3", "r2"]);

    let next = conversation
        .replies_for(&user(1), root.id, MessagePage::before(page[1].id, 2))
        .await?;
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].body, "r1");

    // A reply deleted for Alice drops out of her thread only.
    next[0].delete_for(&user(1)).await?;
    let mine = conversation
        .replies_for(&user(1), root.id, MessagePage::latest(10))
        .await?;
    assert_eq!(mine.len(), 2);

    Ok(())
}

#[laravel::test(app = create)]
async fn previews_respect_what_the_viewer_can_see(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let root = conversation.send(&user(1), "Before Carol").await?;
    let reply = conversation
        .send(&user(2), OutgoingMessage::text("Re").reply_to(root.id))
        .await?;
    conversation.add_participants(&[user(3)]).await?;

    let alice = conversation
        .reply_previews(&user(1), std::slice::from_ref(&reply))
        .await?;
    assert_eq!(alice[&root.id].body, "Before Carol");

    // Carol can't see the root, so she gets no preview of it.
    let carol = conversation.reply_previews(&user(3), &[reply]).await?;
    assert!(carol.is_empty());

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn previews_are_plain_text_when_encrypted(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let root = conversation.send(&user(1), "Secret plan").await?;
    let reply = conversation
        .send(&user(2), OutgoingMessage::text("Ok").reply_to(root.id))
        .await?;

    let previews = conversation.reply_previews(&user(2), &[reply]).await?;
    assert_eq!(previews[&root.id].body, "Secret plan");

    let thread = conversation
        .replies_for(&user(1), root.id, MessagePage::latest(5))
        .await?;
    assert_eq!(thread[0].body, "Ok");

    Ok(())
}

#[laravel::test(app = create)]
async fn the_routes_show_replies_and_counts(app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    let root = app
        .post(format!("{base}/messages"))
        .acting_as(&ALICE)
        .json(json!({ "body": "Lunch?" }))
        .await;
    root.assert_created()
        .assert_json(json!({ "reply_count": 0, "reply_to": null, "attachments": [] }));
    let root_id = root.json()["id"].as_i64().expect("an id");

    app.post(format!("{base}/messages"))
        .acting_as(&BOB)
        .json(json!({ "body": "Yes", "reply_to_id": root_id }))
        .await
        .assert_created()
        .assert_json(json!({
            "reply_to_id": root_id,
            "reply_to": { "id": root_id, "body": "Lunch?", "sender_id": "1", "type": "text" },
        }));

    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_path("1.id", root_id)
        .assert_json_path("1.reply_count", 1)
        .assert_json_path("0.reply_to.id", root_id);

    app.get(format!("{base}/messages/{root_id}/replies"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count_at("", 1)
        .assert_json_path("0.body", "Yes");

    // Replying across conversations is a 422.
    let other = NewConversation::group([CAROL.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    app.post(format!("/api/chat/conversations/{}/messages", other.id))
        .acting_as(&CAROL)
        .json(json!({ "body": "x", "reply_to_id": root_id }))
        .await
        .assert_status(422);

    // Outsiders and missing messages get a 404.
    app.get(format!("{base}/messages/{root_id}/replies"))
        .acting_as(&CAROL)
        .await
        .assert_status(404);
    app.get(format!("{base}/messages/999999/replies"))
        .acting_as(&ALICE)
        .await
        .assert_status(404);

    Ok(())
}

#[laravel::test(app = create)]
async fn search_results_carry_reply_previews(app: Application) -> laravel::Result<()> {
    let mut first = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let mut second = NewConversation::group([ALICE.participant_ref(), CAROL.participant_ref()])
        .start()
        .await?;
    let a = first.send(&ALICE, "Lunch?").await?;
    let b = second.send(&CAROL, "Dinner?").await?;
    first
        .send(&BOB, OutgoingMessage::text("pizza please").reply_to(a.id))
        .await?;
    second
        .send(&ALICE, OutgoingMessage::text("pizza again").reply_to(b.id))
        .await?;

    let response = app
        .get("/api/chat/messages/search?q=pizza")
        .acting_as(&ALICE)
        .await;
    response.assert_ok().assert_json_count_at("", 2);
    let body = response.json();
    assert_eq!(body[0]["reply_to"]["body"], "Dinner?");
    assert_eq!(body[1]["reply_to"]["body"], "Lunch?");

    Ok(())
}
