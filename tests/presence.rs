mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use musonza_chat::events::{ParticipantTyping, PresenceChanged};
use musonza_chat::presence::{contacts_presence, go_offline, heartbeat, presence_of};
use musonza_chat::{ChatError, NewConversation};
use serde_json::json;

fn create() -> Application {
    configure().create()
}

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

fn without_broadcasting() -> Application {
    configure().with_env("CHAT_BROADCAST", "false").create()
}

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };
const MALLORY: User = User { id: 66 };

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

#[laravel::test(app = create)]
async fn typing_goes_to_the_conversation_channel(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;

    conversation.typing(&user(1), true).await?;
    conversation.typing(&user(1), false).await?;

    let channel = format!("private-chat.conversations.{}.0", conversation.id);
    broadcasts.assert_broadcasted_times::<ParticipantTyping>(2);
    broadcasts.assert_broadcasted_where::<ParticipantTyping>(|b| {
        b.channels == [channel.clone()]
            && b.payload
                == json!({
                    "conversation_id": conversation.id,
                    "participant": { "kind": "user", "id": "1" },
                    "typing": true,
                })
    });
    broadcasts.assert_broadcasted_where::<ParticipantTyping>(|b| b.payload["typing"] == false);

    Ok(())
}

#[laravel::test(app = create)]
async fn only_members_can_say_they_are_typing(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;

    assert!(fails_with!(
        conversation.typing(&user(66), true).await,
        ChatError::NotAParticipant(_)
    ));
    broadcasts.assert_not_broadcasted::<ParticipantTyping>();

    Ok(())
}

#[laravel::test(app = create)]
async fn coming_online_is_announced_once(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let first = NewConversation::group([user(1), user(2)]).start().await?;
    let second = NewConversation::direct(&user(1), &user(3)).start().await?;
    NewConversation::direct(&user(2), &user(3)).start().await?;

    let status = heartbeat(&user(1)).await?;
    assert!(status.online);
    assert!(status.last_seen_at.is_some());

    // Still online: a second heartbeat announces nothing.
    app.travel(20.seconds());
    heartbeat(&user(1)).await?;

    broadcasts.assert_broadcasted_times::<PresenceChanged>(1);
    broadcasts.assert_broadcasted_where::<PresenceChanged>(|b| {
        let mut channels = b.channels.clone();
        channels.sort();
        let mut expected = vec![
            format!("private-chat.conversations.{}.0", first.id),
            format!("private-chat.conversations.{}.0", second.id),
        ];
        expected.sort();

        channels == expected
            && b.payload["participant"] == json!({ "kind": "user", "id": "1" })
            && b.payload["online"] == true
            && b.payload.get("conversation_ids").is_none()
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn heartbeats_expire(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    NewConversation::direct(&user(1), &user(2)).start().await?;

    heartbeat(&user(2)).await?;
    assert!(presence_of(&user(1), [user(2)]).await?[&user(2)].online);

    // A minute without a heartbeat, such as a laptop that went to sleep.
    app.travel(61.seconds());
    let status = presence_of(&user(1), [user(2)])
        .await?
        .remove(&user(2))
        .unwrap();
    assert!(!status.online);
    assert!(status.last_seen_at.is_some());

    // Coming back is announced again.
    heartbeat(&user(2)).await?;
    broadcasts.assert_broadcasted_times::<PresenceChanged>(2);

    Ok(())
}

#[laravel::test(app = create)]
async fn going_offline_is_announced(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    NewConversation::direct(&user(1), &user(2)).start().await?;

    // Nothing to announce for someone who was never online.
    go_offline(&user(1)).await?;
    broadcasts.assert_not_broadcasted::<PresenceChanged>();

    heartbeat(&user(1)).await?;
    go_offline(&user(1)).await?;
    go_offline(&user(1)).await?;

    broadcasts.assert_broadcasted_times::<PresenceChanged>(2);
    broadcasts.assert_broadcasted_where::<PresenceChanged>(|b| b.payload["online"] == false);
    assert!(!presence_of(&user(2), [user(1)]).await?[&user(1)].online);

    Ok(())
}

#[laravel::test(app = create)]
async fn strangers_presence_stays_hidden(_app: Application) -> laravel::Result<()> {
    NewConversation::direct(&user(1), &user(2)).start().await?;
    NewConversation::direct(&user(3), &user(4)).start().await?;
    heartbeat(&user(3)).await?;

    let seen = presence_of(&user(1), [user(1), user(2), user(3)]).await?;

    assert!(seen.contains_key(&user(1)));
    assert!(seen.contains_key(&user(2)));
    assert!(!seen.contains_key(&user(3)));
    assert!(!seen[&user(2)].online);
    assert_eq!(seen[&user(2)].last_seen_at, None);

    Ok(())
}

#[laravel::test(app = create)]
async fn contacts_come_online_first(app: Application) -> laravel::Result<()> {
    NewConversation::group([user(1), user(2), user(3), user(4)])
        .start()
        .await?;
    NewConversation::direct(&user(5), &user(6)).start().await?;

    heartbeat(&user(4)).await?;
    go_offline(&user(4)).await?;
    app.travel(5.seconds());
    heartbeat(&user(2)).await?;

    let order: Vec<String> = contacts_presence(&user(1), 100)
        .await?
        .into_iter()
        .map(|status| status.participant.id.into_string())
        .collect();

    // Online, then last seen most recently, then never seen.
    assert_eq!(order, ["2", "4", "3"]);

    Ok(())
}

#[laravel::test(app = without_broadcasting)]
async fn nothing_is_broadcast_when_turned_off(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::direct(&user(1), &user(2)).start().await?;

    conversation.typing(&user(1), true).await?;
    heartbeat(&user(1)).await?;
    go_offline(&user(1)).await?;

    broadcasts.assert_nothing_broadcasted();

    Ok(())
}

#[laravel::test(app = create)]
async fn the_routes(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let base = format!("/api/chat/conversations/{}", conversation.id);

    app.post(format!("{base}/typing"))
        .acting_as(&ALICE)
        .header("X-Socket-ID", "123.456")
        .json(json!({}))
        .await
        .assert_no_content();
    broadcasts.assert_broadcasted_where::<ParticipantTyping>(|b| {
        b.payload["typing"] == true && b.socket.as_deref() == Some("123.456")
    });

    app.post(format!("{base}/typing"))
        .acting_as(&MALLORY)
        .json(json!({ "typing": true }))
        .await
        .assert_not_found();

    app.post("/api/chat/presence")
        .acting_as(&BOB)
        .await
        .assert_ok()
        .assert_json(json!({ "participant": { "kind": "user", "id": "2" }, "online": true }));

    app.get("/api/chat/presence")
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count(1)
        .assert_json_path("0.participant.id", "2")
        .assert_json_path("0.online", true);

    app.get(format!("{base}/presence"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count(2)
        .assert_json_path("0.participant.id", "2")
        .assert_json_path("0.online", true)
        .assert_json_path("1.online", false);

    app.get(format!("{base}/presence"))
        .acting_as(&MALLORY)
        .await
        .assert_not_found();

    app.delete("/api/chat/presence")
        .acting_as(&BOB)
        .await
        .assert_no_content();

    app.get("/api/chat/presence")
        .acting_as(&ALICE)
        .await
        .assert_json_path("0.online", false);

    Ok(())
}
