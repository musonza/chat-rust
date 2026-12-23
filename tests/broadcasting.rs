mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast::{self, Channels};
use laravel::testing::prelude::*;
use musonza_chat::events::{
    ConversationUpdated, MessageDeletedForParticipant, MessageReactionAdded,
    MessageReactionRemoved, MessageRestoredForParticipant, MessageSent, MessagesRead,
    ParticipantRoleChanged, ParticipantsJoined, ParticipantsLeft,
};
use musonza_chat::{ConversationChanges, Message, Messageable, NewConversation, Role};
use serde_json::json;

fn create() -> Application {
    configure().create()
}

/// The chat routes and the channel authorization endpoint, behind the
/// test guard, with Reverb credentials so subscriptions can be signed.
fn configure() -> laravel::foundation::ApplicationBuilder {
    common::configure()
        .with_env("BROADCAST_CONNECTION", "reverb")
        .with_env("REVERB_APP_ID", "chat-test")
        .with_env("REVERB_APP_KEY", "chat-key")
        .with_env("REVERB_APP_SECRET", "chat-secret")
        .with_services(|app| {
            app.instance(HeaderGuard);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .group(|route| {
                        route.prefix("/chat").group(|route| {
                            musonza_chat::http::routes::<User>(route);
                        });

                        let mut channels = Channels::default();
                        musonza_chat::broadcasting::channels::<User>(&mut channels);
                        route.post("/broadcasting/auth", channels);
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

#[laravel::test(app = create)]
async fn a_new_message_goes_to_the_conversation_channel(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    let sent = conversation.send(&user(1), "Hello").await?;

    let channel = format!("private-chat.conversations.{}.0", conversation.id);
    broadcasts.assert_broadcasted_times::<MessageSent>(1);
    broadcasts.assert_broadcasted_where::<MessageSent>(|b| {
        b.name == "MessageSent"
            && b.channels == [channel.clone()]
            && b.payload["message"]["id"] == sent.id
            && b.payload["message"]["body"] == "Hello"
            && b.payload["message"]["type"] == "text"
            && b.payload["sender"] == json!({ "kind": "user", "id": "1" })
            && b.socket.is_none()
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn renames_and_role_changes_are_broadcast(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut group = NewConversation::group([user(1), user(2)])
        .created_by(&user(1))
        .start()
        .await?;

    group
        .update_details_as(&user(1), ConversationChanges::new().name("Ski trip"))
        .await?;
    group
        .update_details_as(&user(1), ConversationChanges::new())
        .await?;
    group.set_role_as(&user(1), &user(2), Role::Admin).await?;

    let channel = format!("private-chat.conversations.{}.0", group.id);
    broadcasts.assert_broadcasted_times::<ConversationUpdated>(1);
    broadcasts.assert_broadcasted_where::<ConversationUpdated>(|b| {
        b.channels == [channel.clone()] && b.payload["name"] == "Ski trip"
    });
    broadcasts.assert_broadcasted_times::<ParticipantRoleChanged>(1);
    broadcasts.assert_broadcasted_where::<ParticipantRoleChanged>(|b| {
        b.channels == [channel.clone()]
            && b.payload["participant"] == json!({ "kind": "user", "id": "2" })
            && b.payload["role"] == "admin"
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn reactions_are_broadcast(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Lunch?").await?;

    message.react(&user(2), "👍").await?;
    message.react(&user(2), "👍").await?;
    message.unreact(&user(2), "👍").await?;

    let channel = format!("private-chat.conversations.{}.0", conversation.id);
    broadcasts.assert_broadcasted_times::<MessageReactionAdded>(1);
    broadcasts.assert_broadcasted_where::<MessageReactionAdded>(|b| {
        b.channels == [channel.clone()]
            && b.payload["reaction"] == "👍"
            && b.payload["message_id"] == message.id
            && b.payload["by"]["id"] == "2"
    });
    broadcasts.assert_broadcasted_times::<MessageReactionRemoved>(1);

    Ok(())
}

#[laravel::test(app = create)]
async fn deleting_for_yourself_reaches_only_your_own_channel(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Oops").await?;

    message.delete_for(&user(2)).await?;
    message.delete_for(&user(2)).await?;
    message.restore_for(&user(2)).await?;
    message.restore_for(&user(2)).await?;

    let own = vec!["private-chat.participants.user.2".to_string()];
    broadcasts.assert_broadcasted_times::<MessageDeletedForParticipant>(1);
    broadcasts.assert_broadcasted_where::<MessageDeletedForParticipant>(|b| {
        b.channels == own && b.payload["message_id"] == message.id
    });
    broadcasts.assert_broadcasted_times::<MessageRestoredForParticipant>(1);
    broadcasts.assert_broadcasted_where::<MessageRestoredForParticipant>(|b| {
        b.channels == own && b.payload["message_id"] == message.id
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn reading_sends_one_receipt_per_new_position(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(1), "One").await?;
    let last = conversation.send(&user(1), "Two").await?;

    conversation.mark_read(&user(2)).await?;
    conversation.mark_read(&user(2)).await?;
    conversation.mark_read(&user(1)).await?;

    broadcasts.assert_broadcasted_times::<MessagesRead>(1);
    broadcasts.assert_broadcasted_where::<MessagesRead>(|b| {
        b.channels == [format!("private-chat.conversations.{}.0", conversation.id)]
            && b.payload
                == json!({
                    "conversation_id": conversation.id,
                    "by": { "kind": "user", "id": "2" },
                    "last_read_message_id": last.id,
                })
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn joining_and_leaving_reach_each_members_own_channel(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;
    // Each change moves the conversation, and is the last event before it.
    let on = |version: i64| format!("private-chat.conversations.{}.{version}", conversation.id);

    broadcasts.assert_broadcasted_where::<ParticipantsJoined>(|b| {
        b.channels
            == [
                on(0),
                "private-chat.participants.user.1".into(),
                "private-chat.participants.user.2".into(),
            ]
    });

    conversation.add_participants(&[user(3)]).await?;
    conversation.remove_participants(&[user(2)]).await?;

    broadcasts.assert_broadcasted_where::<ParticipantsJoined>(|b| {
        b.channels == [on(0), "private-chat.participants.user.3".into()]
            && b.payload["channel_version"] == 1
    });
    broadcasts.assert_broadcasted_where::<ParticipantsLeft>(|b| {
        b.channels == [on(1), "private-chat.participants.user.2".into()]
            && b.payload["channel_version"] == 2
            && b.payload["participants"] == json!([{ "kind": "user", "id": "2" }])
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn odd_kinds_and_ids_get_an_encoded_channel(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let odd = musonza_chat::ParticipantRef::new("App\\User", "ada.l@example.com");
    let conversation = NewConversation::group([user(1), odd]).start().await?;

    broadcasts.assert_broadcasted_where::<ParticipantsJoined>(|b| {
        b.channels
            == [
                format!("private-chat.conversations.{}.0", conversation.id),
                "private-chat.participants.user.1".into(),
                "private-chat.participants.App=5CUser.ada=2El@example=2Ecom".into(),
            ]
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn long_and_odd_ids_still_name_a_channel(_app: Application) -> laravel::Result<()> {
    use musonza_chat::ParticipantRef;
    use musonza_chat::broadcasting::{channel_segment, participant_channel};

    let ada = ParticipantRef::new("user", "ada.l@example.com");
    let channel = participant_channel(&ada).unwrap();
    assert_eq!(
        channel.name(),
        "chat.participants.user.ada=2El@example=2Ecom"
    );

    // Long ids become a fixed-length hash that no written-out id can match.
    let long = "x".repeat(150);
    let segment = channel_segment(&long);
    assert!(segment.starts_with("=H") && segment.len() == 34);
    assert!(participant_channel(&ParticipantRef::new("user", long)).is_some());

    Ok(())
}

#[laravel::test(app = without_broadcasting)]
async fn chat_broadcast_false_turns_it_off(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(1), "Quiet").await?;
    conversation.mark_read(&user(2)).await?;

    broadcasts.assert_nothing_broadcasted();

    Ok(())
}

#[laravel::test(app = create)]
async fn the_senders_own_tab_is_left_out(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;

    app.post(format!(
        "/api/chat/conversations/{}/messages",
        conversation.id
    ))
    .acting_as(&ALICE)
    .header("x-socket-id", "123.456")
    .json(json!({ "body": "Hi Bob" }))
    .await
    .assert_created();

    broadcasts.assert_broadcasted_where::<MessageSent>(|b| b.socket.as_deref() == Some("123.456"));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_malformed_socket_id_is_refused_before_anything_changes(
    app: Application,
) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;

    app.post(format!(
        "/api/chat/conversations/{}/messages",
        conversation.id
    ))
    .acting_as(&ALICE)
    .header("x-socket-id", "not-a-socket")
    .json(json!({ "body": "Hi Bob" }))
    .await
    .assert_status(400);

    assert_eq!(Message::query().count().await?, 0);

    Ok(())
}

async fn subscribe(app: &Application, who: &User, channel: &str) -> u16 {
    app.post("/api/broadcasting/auth")
        .acting_as(who)
        .json(json!({ "socket_id": "123.456", "channel_name": channel }))
        .await
        .status()
        .as_u16()
}

#[laravel::test(app = create)]
async fn only_members_may_listen_to_a_conversation(app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let channel = format!("private-chat.conversations.{}.0", conversation.id);

    assert_eq!(subscribe(&app, &ALICE, &channel).await, 200);
    assert_eq!(subscribe(&app, &MALLORY, &channel).await, 403);
    assert_eq!(
        subscribe(&app, &ALICE, "private-chat.conversations.999.0").await,
        403
    );

    conversation
        .remove_participants(&[BOB.participant_ref()])
        .await?;
    assert_eq!(
        subscribe(&app, &BOB, &channel).await,
        403,
        "a former member can't listen again"
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn only_the_participant_may_listen_to_their_own_channel(app: Application) {
    let _broadcasts = broadcast::fake();
    let granted = app
        .post("/api/broadcasting/auth")
        .acting_as(&ALICE)
        .json(json!({ "socket_id": "123.456", "channel_name": "private-chat.participants.user.1" }))
        .await;
    granted.assert_ok();
    assert!(
        granted.json()["auth"]
            .as_str()
            .is_some_and(|auth| auth.starts_with("chat-key:"))
    );

    assert_eq!(
        subscribe(&app, &ALICE, "private-chat.participants.user.1").await,
        200
    );
    assert_eq!(
        subscribe(&app, &MALLORY, "private-chat.participants.user.1").await,
        403
    );
    assert_eq!(
        subscribe(&app, &ALICE, "private-chat.participants.team.1").await,
        403
    );
}

fn encrypting() -> Application {
    configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

#[laravel::test(app = create)]
async fn new_messages_are_published_without_the_queue(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(1), "Hello").await?;

    let published: Vec<_> = broadcasts
        .broadcast_named("MessageSent")
        .into_iter()
        .filter(|b| b.connection == "reverb")
        .collect();
    assert_eq!(published.len(), 1);
    assert!(!published[0].queued);

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn encrypted_messages_skip_the_queue(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let sent = conversation.send(&user(1), "Secret").await?;

    // Published straight away, so the plain text never sits in a job.
    let published = broadcasts.broadcast_named("MessageSent");
    assert_eq!(published.len(), 1);
    let published = &published[0];
    assert!(!published.queued);
    assert_eq!(
        published.channels,
        [format!("private-chat.conversations.{}.0", conversation.id)]
    );
    assert_eq!(published.payload["message_id"], sent.id);
    assert_eq!(published.payload["message"]["body"], "Secret");
    assert_eq!(
        published.payload["sender"],
        json!({ "kind": "user", "id": "1" })
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn members_join_the_presence_channel_with_their_details(
    app: Application,
) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let conversation = NewConversation::group([ALICE.participant_ref(), BOB.participant_ref()])
        .start()
        .await?;
    let channel = format!("presence-chat.presence.{}.0", conversation.id);

    let granted = app
        .post("/api/broadcasting/auth")
        .acting_as(&ALICE)
        .json(json!({ "socket_id": "123.456", "channel_name": channel }))
        .await;
    granted.assert_ok();
    let member: serde_json::Value =
        serde_json::from_str(granted.json()["channel_data"].as_str().unwrap()).unwrap();
    assert_eq!(member["user_id"], "user:1");
    assert_eq!(member["user_info"]["kind"], "user");
    assert_eq!(member["user_info"]["id"], "1");
    assert!(member["user_info"]["details"].is_null());

    assert_eq!(subscribe(&app, &MALLORY, &channel).await, 403);

    conversation
        .remove_participants(&[BOB.participant_ref()])
        .await?;
    assert_eq!(subscribe(&app, &BOB, &channel).await, 403);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_very_large_group_hears_in_parts(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let everyone: Vec<_> = (1..=500).map(user).collect();
    let conversation = NewConversation::group(everyone.clone()).start().await?;
    conversation.remove_participants(&everyone[1..]).await?;

    for (name, people) in [
        ("ParticipantsJoined", &everyone[..]),
        ("ParticipantsLeft", &everyone[1..]),
    ] {
        let parts = broadcasts.broadcast_named(name);
        assert!(parts.len() > 1, "{name}: {}", parts.len());
        assert!(parts.iter().all(|part| !part.queued));

        let named: Vec<&str> = parts
            .iter()
            .flat_map(|part| part.payload["participants"].as_array().unwrap())
            .map(|who| who["id"].as_str().unwrap())
            .collect();
        let expected: Vec<&str> = people.iter().map(|who| who.id.as_str()).collect();
        assert_eq!(named, expected);
    }

    Ok(())
}
