//! What someone who is removed, or who joined later, must not get: live
//! updates, hidden history, and changes that were already under way.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{HeaderGuard, User, create_jobs_table, user};
use laravel::auth::Authenticate;
use laravel::broadcast::{self, Channels};
use laravel::db::{AssertSqlSafe, Driver};
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use musonza_chat::events::MessageEdited;
use musonza_chat::{
    Bot, BotTurn, ChatError, Conversation, ConversationChanges, Incoming, MemberRemoval, Message,
    NewAttachment, NewConversation, OutgoingMessage, Participant, ParticipantId, ParticipantRef,
    RegistersBots, RegistersParticipantKinds, Resolved, Role, TABLE_PREFIX,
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

/// Runs `action` while `change`, which changes who is in `group` or their
/// roles, is already under way but not committed. So what `action` reads
/// first is from before, and what it writes comes after.
///
/// Only on MySQL and MariaDB. A test has one connection to the others (see
/// `common`), where `action` starts once `change` is done.
async fn during<T>(
    group: &Conversation,
    change: impl AsyncFnOnce() -> laravel::Result<()>,
    action: impl Future<Output = laravel::Result<T>>,
) -> laravel::Result<laravel::Result<T>> {
    let changed = Notify::new();
    let connection = common::chat_connection()?;
    let (committed, outcome) = tokio::join!(
        connection.transaction(async |_| {
            change().await?;
            // Hold the rows that `action` writes, so it can't finish early.
            Conversation::query()
                .filter(Conversation::id.eq(group.id))
                .lock_for_update()
                .first()
                .await?;
            Participant::query()
                .filter(Participant::conversation_id.eq(group.id))
                .lock_for_update()
                .get()
                .await?;
            changed.notify_one();
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok(())
        }),
        async {
            changed.notified().await;
            action.await
        }
    );
    committed?;

    Ok(outcome)
}

/// Alice (1) and Bob (2), who are admins, and Carol (3), a member.
async fn with_two_admins() -> laravel::Result<Conversation> {
    let group = NewConversation::group([user(1), user(2), user(3)])
        .created_by(&user(1))
        .start()
        .await?;
    group.set_role_unchecked(&user(2), Role::Admin).await?;

    Ok(group)
}

/// How Bob stops being an admin of a group.
#[derive(Clone, Copy, Debug)]
enum Loses {
    Role,
    Membership,
}

impl Loses {
    async fn apply(self, group: &Conversation) -> laravel::Result<()> {
        match self {
            Self::Role => {
                group.set_role_unchecked(&user(2), Role::Member).await?;
            }
            Self::Membership => group.remove_participants(&[user(2)]).await?,
        }

        Ok(())
    }
}

/// What went wrong, for comparing.
fn refusal<T>(outcome: laravel::Result<T>) -> String {
    outcome.map_or_else(|error| error.to_string(), |_| "nothing".into())
}

#[laravel::test(app = create)]
async fn a_former_admin_removes_nobody(_app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let (bob, carol) = (user(2), user(3));
    let mut refusals = Vec::new();
    let mut stayed = Vec::new();

    for loses in [Loses::Role, Loses::Membership] {
        let group = with_two_admins().await?;
        let removal = group.remove_participant_as(&bob, &carol, MemberRemoval::Admins);
        refusals.push(refusal(
            during(&group, async || loses.apply(&group).await, removal).await?,
        ));
        stayed.push(group.has_participant(&carol).await?);
    }

    assert_eq!(
        refusals,
        [
            ChatError::NotAllowedToRemove.to_string(),
            ChatError::NotAParticipant(bob.key()).to_string(),
        ]
    );
    assert_eq!(stayed, [true, true]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_former_admin_renames_nothing(_app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let bob = user(2);
    let mut refusals = Vec::new();
    let mut names = Vec::new();

    for loses in [Loses::Role, Loses::Membership] {
        let group = with_two_admins().await?;
        let mut copy = group.clone();
        let rename = copy.update_details_as(&bob, ConversationChanges::new().name("Bob's"));
        refusals.push(refusal(
            during(&group, async || loses.apply(&group).await, rename).await?,
        ));
        names.push(Conversation::find_or_fail(group.id).await?.name);
    }

    assert_eq!(
        refusals,
        [
            ChatError::NotAllowedToEditConversation.to_string(),
            ChatError::NotAParticipant(bob.key()).to_string(),
        ]
    );
    assert_eq!(names, [None, None]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_former_admin_changes_no_roles(_app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let (bob, carol) = (user(2), user(3));
    let mut refusals = Vec::new();
    let mut promoted = Vec::new();

    for loses in [Loses::Role, Loses::Membership] {
        let group = with_two_admins().await?;
        let promotion = group.set_role_as(&bob, &carol, Role::Admin);
        refusals.push(refusal(
            during(&group, async || loses.apply(&group).await, promotion).await?,
        ));
        let carol = group.participation(&carol).await?.expect("a member");
        promoted.push(carol.is_admin());
    }

    assert_eq!(
        refusals,
        [
            ChatError::NotAnAdmin.to_string(),
            ChatError::NotAParticipant(bob.key()).to_string(),
        ]
    );
    assert_eq!(promoted, [false, false]);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_former_member_unpins_and_unsends_nothing(_app: Application) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let bob = user(2);
    let mut refusals = Vec::new();

    let mut group = with_two_admins().await?;
    let message = group.send(&bob, "Mine").await?;
    message.pin(&user(1)).await?;
    let removed = async || {
        // Hold the message and its pin too.
        Message::query()
            .filter(Message::id.eq(message.id))
            .lock_for_update()
            .first()
            .await?;
        message.unpin(&user(1)).await?;
        message.pin(&user(1)).await?;
        Loses::Membership.apply(&group).await
    };
    refusals.push(refusal(during(&group, removed, message.unpin(&bob)).await?));
    assert!(message.is_pinned().await?);

    group.add_participants(&[user(2)]).await?;
    let mut copy = message.clone();
    refusals.push(refusal(during(&group, removed, copy.unsend(&bob)).await?));
    assert_eq!(Message::find_or_fail(message.id).await?.body, "Mine");

    let expected = ChatError::NotAParticipant(bob.key()).to_string();
    assert_eq!(refusals, [expected.clone(), expected]);

    Ok(())
}

/// Carol (3) joins `group` while `action` is under way, right when that
/// first reads who the members are. Like [`during`], only on MySQL and
/// MariaDB. An `alter table` that waits for her transaction makes everyone
/// who reads the members wait too, until she is in and the channels have
/// moved. Reading only the conversation doesn't wait.
async fn while_carol_joins<T>(
    group: &Conversation,
    action: impl Future<Output = T>,
) -> laravel::Result<T> {
    let connection = common::chat_connection()?;
    if !matches!(connection.driver(), Driver::MySql | Driver::MariaDb) {
        group.add_participants(&[user(3)]).await?;
        return Ok(action.await);
    }

    let pause = || tokio::time::sleep(Duration::from_millis(300));
    let (joining, altering) = (Notify::new(), Notify::new());
    let (joined, altered, outcome) = tokio::join!(
        connection.transaction(async |_| {
            group.add_participants(&[user(3)]).await?;
            joining.notify_one();
            // Until the others wait.
            pause().await;
            pause().await;
            Ok(())
        }),
        async {
            joining.notified().await;
            altering.notify_one();
            let sql = format!("alter table {TABLE_PREFIX}participants comment 'Changed'");
            connection.query(AssertSqlSafe(sql)).statement().await
        },
        async {
            altering.notified().await;
            pause().await;
            action.await
        }
    );
    joined?;
    altered?;

    Ok(outcome)
}

#[laravel::test(app = create)]
async fn someone_joining_does_not_get_the_channels_from_before(
    app: Application,
) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let carol = User { id: 3 };
    let mut allowed = Vec::new();

    for which in 0..2 {
        let group = NewConversation::group([user(1), user(2)]).start().await?;
        let before = channels(&app, group.id).await[which].clone();
        allowed.push(while_carol_joins(&group, may_subscribe(&app, &carol, &before)).await?);

        let now = &channels(&app, group.id).await[which];
        assert_ne!(*now, before);
        assert!(may_subscribe(&app, &carol, now).await);
    }
    assert_eq!(allowed, [false, false]);

    Ok(())
}

#[laravel::test(app = create)]
async fn nothing_reaches_the_channels_an_anonymized_person_was_on(
    app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let direct = Conversation::find_or_start_direct(&user(1), &user(2)).await?;
    let apart = NewConversation::group([user(1), user(3)]).start().await?;
    let mut old = Vec::new();
    for conversation in [&group, &direct] {
        for channel in channels(&app, conversation.id).await {
            assert!(may_subscribe(&app, &BOB, &channel).await);
            old.push(channel);
        }
    }

    musonza_chat::participants::anonymize(&[user(2)]).await?;

    // The others are told where to go on, without a word on who it was.
    let told: Vec<_> = broadcasts
        .broadcast_named("ParticipantsLeft")
        .into_iter()
        .filter(|told| told.connection == "reverb")
        .collect();
    assert_eq!(told.len(), 2);
    for (told, conversation) in told.iter().zip([&group, &direct]) {
        assert_eq!(
            told.channels,
            [format!("private-chat.conversations.{}.0", conversation.id)]
        );
        assert_eq!(
            told.payload,
            json!({
                "conversation_id": conversation.id,
                "participants": [],
                "channel_version": 1,
            })
        );
    }

    let later = broadcast::fake();
    for mut conversation in [group, direct, apart.clone()] {
        let mut message = conversation.send(&user(1), "Now that Bob is gone").await?;
        message.edit(&user(1), "He was all right").await?;
        conversation.typing(&user(1), true).await?;
        musonza_chat::presence::heartbeat(&user(1)).await?;

        let now = channels(&app, conversation.id).await;
        for name in [
            "MessageSent",
            "MessageEdited",
            "ParticipantTyping",
            "PresenceChanged",
        ] {
            for sent in later.broadcast_named(name) {
                assert!(sent.channels.iter().all(|channel| !old.contains(channel)));
            }
        }
        for channel in &now {
            assert!(may_subscribe(&app, &ALICE, channel).await);
            assert!(!may_subscribe(&app, &BOB, channel).await);
        }
    }
    for channel in &old {
        assert!(!may_subscribe(&app, &ALICE, channel).await);
        assert!(!may_subscribe(&app, &BOB, channel).await);
    }
    // Conversations they were not in stay where they are.
    assert_eq!(
        Conversation::find_or_fail(apart.id).await?.channel_version,
        0
    );

    Ok(())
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

/// Bob (2) sends a message with files, and `meanwhile` happens once the
/// first is stored, so after the first check of who he is. Whether that came
/// before the message was saved. A send refused because he is no member fell
/// inside `meanwhile`, after he was removed and before he was added back.
async fn while_uploading(
    disk: &storage::Disk,
    group: &Conversation,
    reply_to: Option<i64>,
    meanwhile: impl Future<Output = laravel::Result<()>>,
) -> laravel::Result<(laravel::Result<Message>, bool)> {
    let mut upload = OutgoingMessage::text("Late");
    if let Some(id) = reply_to {
        upload = upload.reply_to(id);
    }
    for n in 0..10 {
        upload = upload.attach(NewAttachment::bytes(
            vec![b'x'; 2_000_000],
            format!("{n}.txt"),
        ));
    }

    let (before, bob) = (files(disk).await?.len(), user(2));
    let mut copy = group.clone();
    let messages = Message::query().count().await?;
    let (sent, in_time) = tokio::join!(copy.send(&bob, upload), async {
        while files(disk).await?.len() == before {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        meanwhile.await?;
        Ok::<_, laravel::Error>(Message::query().count().await? == messages)
    });

    let halfway = sent.as_ref().is_err_and(|error| {
        matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::NotAParticipant(_))
        )
    });

    Ok((sent, in_time? && !halfway))
}

#[laravel::test(app = create)]
async fn an_upload_from_before_someone_was_added_back_follows_the_new_membership(
    _app: Application,
) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let _broadcasts = broadcast::fake();
    let mut tried = 0;

    for _ in 0..5 {
        let mut group = NewConversation::group([user(1), user(2)]).start().await?;
        let old = group.send(&user(1), "Before").await?;
        let again = async || {
            group.remove_participants(&[user(2)]).await?;
            group.add_participants(&[user(2)]).await
        };

        // The message it replies to is hidden from him now.
        let (sent, in_time) = while_uploading(&disk, &group, Some(old.id), again()).await?;
        if !in_time {
            continue;
        }
        assert!(matches!(
            sent.expect_err("a reply to a hidden message")
                .downcast_ref::<ChatError>(),
            Some(ChatError::InvalidReplyTarget)
        ));

        // Without a reply it is his first message since.
        let (sent, in_time) = while_uploading(&disk, &group, None, again()).await?;
        if !in_time {
            continue;
        }
        let member = group.participation(&user(2)).await?.expect("a member");
        assert_eq!(member.last_read_message_id, Some(sent?.id));
        tried += 1;
    }
    assert!(tried > 0, "Bob was never added back in time");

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

/// Answers once it is told to, a word at a time.
#[derive(Clone, Default)]
struct Thinker {
    asked: Arc<Notify>,
    go_on: Arc<Notify>,
}

impl Bot for Thinker {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", 2)
    }

    fn should_reply(&self, _incoming: &Incoming) -> bool {
        true
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        self.asked.notify_one();
        self.go_on.notified().await;
        Ok(Some(format!("thought: {}", turn.message.body).into()))
    }
}

fn with_a_thinker() -> Application {
    configure()
        .with_services(|app| {
            let thinker = Thinker::default();
            app.instance(thinker.clone());
            app.chat_bots().add(thinker);
        })
        .create()
}

#[laravel::test(app = with_a_thinker)]
async fn a_bot_changed_while_it_thinks_answers_only_what_it_can_see(
    _app: Application,
) -> laravel::Result<()> {
    let _broadcasts = broadcast::fake();
    let thinker = laravel::resolve::<Thinker>().await?;
    let bot = thinker.participant();
    let mut answered = Vec::new();

    for (removed, added) in [(false, false), (true, false), (true, true)] {
        let group = NewConversation::group([user(1), bot.clone()])
            .start()
            .await?;
        let mut copy = group.clone();
        let alice = user(1);
        // In tests the job runs as part of sending.
        let (sent, changed) = tokio::join!(copy.send(&alice, "Hello?"), async {
            thinker.asked.notified().await;
            if removed {
                group
                    .remove_participants(std::slice::from_ref(&bot))
                    .await?;
            }
            if added {
                group.add_participants(std::slice::from_ref(&bot)).await?;
            }
            thinker.go_on.notify_one();
            Ok::<_, laravel::Error>(())
        });
        changed?;
        // Not an error either: there is just nothing left to answer.
        sent?;
        answered.push(
            Message::query()
                .filter(Message::conversation_id.eq(group.id) & Message::sender_type.eq("bot"))
                .exists()
                .await?,
        );
    }
    assert_eq!(answered, [true, false, false]);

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
