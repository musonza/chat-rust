mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast;
use laravel::testing::prelude::*;
use musonza_chat::events::{MessagePinned, MessageUnpinned};
use musonza_chat::{ChatError, InboxOptions, MessagePage, Messageable, NewConversation, inbox};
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
const MALLORY: User = User { id: 66 };

#[laravel::test(app = create)]
async fn members_pin_messages_for_everyone(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let first = conversation.send(&user(1), "Agenda").await?;
    let second = conversation.send(&user(2), "Wifi password").await?;

    assert!(first.pin(&user(2)).await?);
    assert!(!first.pin(&user(3)).await?, "pinning twice is a no-op");
    assert!(second.pin(&user(3)).await?);
    assert!(first.is_pinned().await?);

    // Most recently pinned first, the same for everyone.
    let pinned = conversation
        .pinned_messages(&user(1), MessagePage::latest(25))
        .await?;
    let ids: Vec<i64> = pinned.iter().map(|m| m.id).collect();
    assert_eq!(ids, [second.id, first.id]);

    let channel = format!("private-chat.conversations.{}.0", conversation.id);
    broadcasts.assert_broadcasted_times::<MessagePinned>(2);
    broadcasts.assert_broadcasted_where::<MessagePinned>(|b| {
        b.channels == [channel.clone()]
            && b.payload["message_id"] == first.id
            && b.payload["by"]["id"] == "2"
    });

    assert!(first.unpin(&user(1)).await?);
    assert!(!first.unpin(&user(1)).await?);
    broadcasts.assert_broadcasted_times::<MessageUnpinned>(1);
    assert_eq!(
        conversation
            .pinned_messages(&user(1), MessagePage::latest(25))
            .await?
            .len(),
        1
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn strangers_and_unsent_messages_cant_be_pinned(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = conversation.send(&user(1), "Oops").await?;

    let refused = message.pin(&user(66)).await.expect_err("a stranger");
    assert!(matches!(
        refused.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));

    // Unsending unpins, and an unsent message can't be pinned again.
    message.pin(&user(2)).await?;
    message.unsend(&user(1)).await?;
    assert!(!message.is_pinned().await?);
    let refused = message.pin(&user(2)).await.expect_err("unsent");
    assert!(matches!(
        refused.downcast_ref::<ChatError>(),
        Some(ChatError::MessageUnsent)
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn pins_respect_what_each_member_hid(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let old = conversation.send(&user(1), "Old news").await?;
    old.pin(&user(1)).await?;
    let deleted = conversation.send(&user(1), "Deleted for Carol").await?;
    deleted.pin(&user(1)).await?;

    conversation.clear(&user(2)).await?;
    deleted.delete_for(&user(3)).await?;

    assert_eq!(
        conversation
            .pinned_messages(&user(1), MessagePage::latest(25))
            .await?
            .len(),
        2
    );
    assert!(
        conversation
            .pinned_messages(&user(2), MessagePage::latest(25))
            .await?
            .is_empty()
    );
    let carol: Vec<i64> = conversation
        .pinned_messages(&user(3), MessagePage::latest(25))
        .await?
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(carol, [old.id]);

    Ok(())
}

#[laravel::test(app = create)]
async fn pinned_conversations_lead_the_inbox(_app: Application) -> laravel::Result<()> {
    let mut quiet = NewConversation::group([user(1), user(2)])
        .name("Quiet")
        .start()
        .await?;
    quiet.send(&user(2), "Hi").await?;
    let mut busy = NewConversation::group([user(1), user(3)])
        .name("Busy")
        .start()
        .await?;
    busy.send(&user(3), "Newer").await?;

    let names = |entries: Vec<musonza_chat::InboxEntry>| -> Vec<String> {
        entries
            .into_iter()
            .map(|e| e.conversation.name.unwrap_or_default())
            .collect()
    };

    assert_eq!(
        names(inbox(&user(1), InboxOptions::default()).await?),
        ["Busy", "Quiet"]
    );

    let pinned = quiet.pin_for(&user(1)).await?;
    assert!(pinned.is_pinned());
    assert_eq!(
        names(inbox(&user(1), InboxOptions::default()).await?),
        ["Quiet", "Busy"]
    );

    // Only Alice sees it pinned.
    assert!(!quiet.participation(&user(2)).await?.unwrap().is_pinned());

    // The limit counts pinned conversations too.
    let one = InboxOptions {
        limit: 1,
        ..InboxOptions::default()
    };
    assert_eq!(names(inbox(&user(1), one).await?), ["Quiet"]);

    quiet.unpin_for(&user(1)).await?;
    assert_eq!(
        names(inbox(&user(1), InboxOptions::default()).await?),
        ["Busy", "Quiet"]
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn pins_and_mutes_work_through_the_api(app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let message = conversation.send(&ALICE, "Pin me").await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{base}/messages/{}/pin", message.id))
        .acting_as(&BOB)
        .await
        .assert_no_content();

    app.get(format!("{base}/pins"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count_at("", 1)
        .assert_json_path("0.id", message.id)
        .assert_json_path("0.pinned", true);

    app.get(format!("{base}/messages"))
        .acting_as(&ALICE)
        .await
        .assert_json_path("0.pinned", true);

    app.delete(format!("{base}/messages/{}/pin", message.id))
        .acting_as(&ALICE)
        .await
        .assert_no_content();
    app.get(format!("{base}/pins"))
        .acting_as(&ALICE)
        .await
        .assert_json_count_at("", 0);

    // Strangers get a 404, as on every conversation route.
    app.post(format!("{base}/messages/{}/pin", message.id))
        .acting_as(&MALLORY)
        .await
        .assert_not_found();

    let muted = app
        .put(format!("{base}/mute"))
        .acting_as(&BOB)
        .json(json!({ "minutes": 60 }))
        .await;
    muted.assert_ok();
    assert!(muted.json()["muted_until"].is_string());
    assert!(conversation.participation(&BOB).await?.unwrap().is_muted());

    app.put(format!("{base}/mute"))
        .acting_as(&BOB)
        .json(json!({ "minutes": 0 }))
        .await
        .assert_status(422);

    app.delete(format!("{base}/mute"))
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json_path("muted_at", json!(null));

    app.put(format!("{base}/pin"))
        .acting_as(&BOB)
        .await
        .assert_ok();
    app.get("/api/chat/conversations")
        .acting_as(&BOB)
        .await
        .assert_json_path_where("0.participant.pinned_at", |v: serde_json::Value| {
            v.is_string()
        });

    Ok(())
}
