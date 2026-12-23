//! What someone who is removed, or who joined later, must not get: live
//! updates, hidden history, and changes that were already under way.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{HeaderGuard, User, create_jobs_table, user};
use laravel::auth::Authenticate;
use laravel::broadcast::{self, Channels};
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use musonza_chat::events::MessageEdited;
use musonza_chat::{
    Bot, BotTurn, ChatError, Incoming, MemberRemoval, Message, NewAttachment, NewConversation,
    OutgoingMessage, ParticipantId, ParticipantRef, RegistersBots, RegistersParticipantKinds,
    Resolved, Role,
};
use serde_json::{Value, json};
use tokio::sync::Notify;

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

fn create() -> Application {
    configure().create()
}

fn encrypting() -> Application {
    configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

const ALICE: User = User { id: 1 };
const BOB: User = User { id: 2 };

/// The conversation's channels, as a client works them out from the API.
async fn channels(app: &Application, id: i64) -> [String; 2] {
    let shown = app
        .get(format!("/api/chat/conversations/{id}"))
        .acting_as(&ALICE)
        .await;
    let version = &shown.json()["channel_version"];

    [
        format!("private-chat.conversations.{id}.{version}"),
        format!("presence-chat.presence.{id}.{version}"),
    ]
}

async fn may_subscribe(app: &Application, who: &User, channel: &str) -> bool {
    let status = app
        .post("/api/broadcasting/auth")
        .acting_as(who)
        .json(json!({ "socket_id": "123.456", "channel_name": channel }))
        .await
        .status()
        .as_u16();
    assert!(matches!(status, 200 | 403), "{status}");

    status == 200
}

#[laravel::test(app = create)]
async fn nothing_reaches_the_channels_a_removed_member_was_on(
    app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let group = NewConversation::group([user(1), user(2)])
        .created_by(&user(1))
        .start()
        .await?;
    let old = channels(&app, group.id).await;
    assert!(may_subscribe(&app, &BOB, &old[0]).await);

    // Loaded before the removal, like a slow request's copy.
    let mut stale = group.clone();
    group.remove_participants(&[user(2)]).await?;

    let mut message = stale.send(&user(1), "Now that Bob is gone").await?;
    message.edit(&user(1), "He was all right").await?;
    message.react(&user(1), "👍").await?;
    message.unreact(&user(1), "👍").await?;
    message.pin(&user(1)).await?;
    message.unpin(&user(1)).await?;
    message.unsend(&user(1)).await?;
    message.remove().await?;
    stale.typing(&user(1), true).await?;
    stale.add_participants(&[user(3)]).await?;
    stale.mark_read(&user(3)).await?;
    stale.set_role_as(&user(1), &user(3), Role::Admin).await?;
    musonza_chat::presence::heartbeat(&user(1)).await?;

    let new = channels(&app, group.id).await;
    for name in [
        "MessageSent",
        "MessageEdited",
        "MessageReactionAdded",
        "MessageReactionRemoved",
        "MessagePinned",
        "MessageUnpinned",
        "MessageUnsent",
        "MessageRemoved",
        "ParticipantTyping",
        "ParticipantRoleChanged",
        "PresenceChanged",
    ] {
        let sent = broadcasts.broadcast_named(name);
        assert!(!sent.is_empty(), "{name} was not broadcast");
        for broadcast in sent {
            assert!(!broadcast.channels.contains(&old[0]), "{name} reaches Bob");
        }
    }

    for channel in old.iter().chain(&new) {
        assert!(!may_subscribe(&app, &BOB, channel).await, "{channel}");
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn everyone_is_told_where_to_listen_next(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let old = channels(&app, group.id).await;

    app.delete(format!(
        "/api/chat/conversations/{}/participants/2",
        group.id
    ))
    .acting_as(&BOB)
    .header("x-socket-id", "123.456")
    .await
    .assert_no_content();
    // Nobody to remove, so nobody has to move.
    group.remove_participants(&[user(2)]).await?;

    let left = broadcasts.broadcast_named("ParticipantsLeft");
    assert!(!left.is_empty());
    for left in left {
        assert_eq!(
            left.channels,
            [old[0].clone(), "private-chat.participants.user.2".into()]
        );
        assert_eq!(left.payload["channel_version"], 1);
        assert_eq!(left.socket, None, "the tab that asked has to move too");
    }
    let new = channels(&app, group.id).await;
    assert_eq!(new[0], format!("private-chat.conversations.{}.1", group.id));
    for channel in &new {
        assert!(may_subscribe(&app, &ALICE, channel).await, "{channel}");
    }
    // Old ones, and guesses at later ones, are nobody's.
    for version in ["0", "2", "-1"] {
        let channel = format!("private-chat.conversations.{}.{version}", group.id);
        assert!(!may_subscribe(&app, &ALICE, &channel).await, "{channel}");
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn a_reply_being_streamed_stops_reaching_a_removed_member(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut group = NewConversation::group([user(1), user(2)]).start().await?;
    let question = group.send(&user(1), "Tell us").await?;
    let turn = BotTurn::new(user(9), group.clone(), question, Vec::new());

    let mut stream = turn.stream().await.every(Duration::ZERO);
    stream.push("For everyone").await;
    group.remove_participants(&[user(2)]).await?;
    stream.push("For Alice only").await;

    let channels: Vec<_> = broadcasts
        .broadcast_named("BotReplyDelta")
        .into_iter()
        .flat_map(|delta| delta.channels)
        .collect();
    let on = |version: i64| format!("private-chat.conversations.{}.{version}", group.id);
    assert_eq!(channels, [on(0), on(1)]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_new_member_moves_the_conversation(app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let old = channels(&app, group.id).await;

    group.add_participants(&[user(3)]).await?;
    // Already in, so nobody has to move.
    group.add_participants(&[user(3)]).await?;

    let new = channels(&app, group.id).await;
    assert_eq!(new[0], format!("private-chat.conversations.{}.1", group.id));
    let joined = broadcasts.broadcast_named("ParticipantsJoined").pop();
    let joined = joined.expect("a broadcast");
    assert_eq!(
        joined.channels,
        [old[0].clone(), "private-chat.participants.user.3".into()]
    );
    assert_eq!(joined.payload["channel_version"], 1);
    for channel in &old {
        assert!(!may_subscribe(&app, &User { id: 3 }, channel).await);
    }
    for channel in &new {
        assert!(may_subscribe(&app, &User { id: 3 }, channel).await);
        assert!(may_subscribe(&app, &ALICE, channel).await);
    }

    Ok(())
}

fn showing_history() -> Application {
    configure()
        .with_env("CHAT_NEW_MEMBERS_SEE_HISTORY", "true")
        .create()
}

#[laravel::test(app = showing_history)]
async fn nobody_moves_when_new_members_see_everything(app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let old = channels(&app, group.id).await;

    group.add_participants(&[user(3)]).await?;
    assert_eq!(channels(&app, group.id).await, old);
    group.remove_participants(&[user(3)]).await?;
    assert_ne!(channels(&app, group.id).await, old);

    Ok(())
}

async fn edits_carry_no_text() -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut group = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = group.send(&user(1), "The old secret").await?;
    group.add_participants(&[user(3)]).await?;
    assert!(group.visible_message(&user(3), message.id).await?.is_none());

    message.edit(&user(1), "The new secret").await?;

    broadcasts.assert_broadcasted_times::<MessageEdited>(1);
    let edited = broadcasts.broadcast_named("MessageEdited").remove(0);
    assert!(!edited.payload.to_string().contains("secret"));
    assert_eq!(edited.payload["message_id"], message.id);

    Ok(())
}

#[laravel::test(app = create)]
async fn an_edit_does_not_show_hidden_history(_app: Application) -> laravel::Result<()> {
    edits_carry_no_text().await
}

#[laravel::test(app = encrypting)]
async fn an_encrypted_edit_does_not_either(_app: Application) -> laravel::Result<()> {
    edits_carry_no_text().await
}

async fn files(disk: &storage::Disk) -> laravel::Result<Vec<String>> {
    disk.all_files("").try_collect().await
}

#[laravel::test(app = create)]
async fn a_message_still_uploading_when_its_sender_is_removed_is_refused(
    _app: Application,
) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let _broadcasts = broadcast::fake();
    let mut refused = 0;

    for _ in 0..5 {
        let group = NewConversation::group([user(1), user(2)]).start().await?;
        let mut copy = group.clone();
        let mut upload = OutgoingMessage::text("Still here?");
        for n in 0..10 {
            upload = upload.attach(NewAttachment::bytes(
                vec![b'x'; 2_000_000],
                format!("{n}.txt"),
            ));
        }

        let bob = user(2);
        let (sent, removed) = tokio::join!(copy.send(&bob, upload), async {
            // The membership check has passed once the first file is there.
            while files(&disk).await?.is_empty() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            group.remove_participants(&[user(2)]).await?;
            Message::query().count().await
        });

        let saved = Message::query().count().await?;
        assert_eq!(saved, removed?, "a message was saved after the removal");
        if let Err(error) = sent {
            assert!(matches!(
                error.downcast_ref::<ChatError>(),
                Some(ChatError::NotAParticipant(_))
            ));
            refused += 1;
        }

        // The refused message's files are gone.
        let kept = musonza_chat::Attachment::query().get().await?;
        assert_eq!(files(&disk).await?.len(), kept.len());
        for file in kept {
            disk.delete(&file.path).await?;
        }
    }
    assert!(refused > 0, "the removal never came first");

    Ok(())
}

struct Echo;

impl Bot for Echo {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", 1)
    }

    fn should_reply(&self, _incoming: &Incoming) -> bool {
        true
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        Ok(Some(format!("echo: {}", turn.message.body).into()))
    }
}

fn with_a_bot() -> Application {
    configure()
        .with_env("QUEUE_CONNECTION", "database")
        .with_services(|app| {
            app.chat_bots().add(Echo);
        })
        .create()
}

#[laravel::test(app = with_a_bot)]
async fn a_bot_added_back_does_not_answer_what_it_can_no_longer_see(
    app: Application,
) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    create_jobs_table().await?;
    let bot = ParticipantRef::new("bot", 1);
    let mut group = NewConversation::group([user(1), user(2), bot.clone()])
        .start()
        .await?;

    group.send(&user(1), "Before").await?;
    group
        .remove_participants(std::slice::from_ref(&bot))
        .await?;
    group.add_participants(std::slice::from_ref(&bot)).await?;
    group.send(&user(1), "After").await?;
    app.command("queue:work --stop-when-empty")
        .await
        .assert_successful();

    let bodies: Vec<_> = Message::query()
        .order_by(Message::id)
        .get()
        .await?
        .into_iter()
        .map(|message| message.body)
        .collect();
    assert_eq!(bodies, ["Before", "After", "echo: After"]);

    Ok(())
}

/// Set while a resolver is being asked, which then waits for `go_on`.
#[derive(Clone, Default)]
struct Slow {
    on: Arc<AtomicBool>,
    asked: Arc<Notify>,
    go_on: Arc<Notify>,
}

fn slow_resolver() -> Application {
    configure()
        .with_services(|app| {
            let slow = Slow::default();
            app.instance(slow.clone());
            app.chat_participants()
                .kind("user", move |ids: Vec<ParticipantId>| {
                    let slow = slow.clone();
                    async move {
                        if slow.on.load(Ordering::SeqCst) {
                            slow.asked.notify_one();
                            slow.go_on.notified().await;
                        }
                        Ok(ids
                            .into_iter()
                            .map(|id| (id, Value::Null))
                            .collect::<Resolved>())
                    }
                });
        })
        .create()
}

#[laravel::test(app = slow_resolver)]
async fn someone_removed_while_adding_people_adds_nobody(_app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let slow = laravel::resolve::<Slow>().await?;
    let group = NewConversation::group([user(1), user(2)]).start().await?;

    slow.on.store(true, Ordering::SeqCst);
    let bob = user(2);
    let more = [user(2), user(3)];
    let (added, removed) = tokio::join!(
        group.add_participants_as(&bob, &more, MemberRemoval::AnyMember),
        async {
            slow.asked.notified().await;
            let removed = group.remove_participants(&[user(2)]).await;
            slow.go_on.notify_one();
            removed
        }
    );

    removed?;
    assert!(matches!(
        added.unwrap_err().downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));
    assert_eq!(group.participant_count().await?, 1);

    Ok(())
}
