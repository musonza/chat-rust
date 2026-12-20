mod common;

use std::sync::{Arc, Mutex};

use common::user;
use laravel::foundation::Application;
use laravel::queue;
use musonza_chat::bots::ReplyAsBot;
use musonza_chat::{
    Bot, BotTurn, Bots, Conversation, MessagePage, NewConversation, OutgoingMessage,
    ParticipantRef, RegistersBots, TranscriptLine,
};

fn echo_ref() -> ParticipantRef {
    ParticipantRef::new("bot", 1)
}

fn parrot_ref() -> ParticipantRef {
    ParticipantRef::new("bot", 2)
}

/// Answers with what it was told, and keeps each turn's transcript.
#[derive(Clone, Default)]
struct Echo {
    seen: Arc<Mutex<Vec<Vec<TranscriptLine>>>>,
}

impl Bot for Echo {
    fn participant(&self) -> ParticipantRef {
        echo_ref()
    }

    fn handle(&self) -> Option<&str> {
        Some("echo")
    }

    fn history_limit(&self) -> u64 {
        3
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        self.seen.lock().unwrap().push(turn.transcript());

        Ok(Some(format!("echo: {}", turn.message.body).into()))
    }
}

/// Answers every message, even in groups, and never stays quiet.
struct Parrot;

impl Bot for Parrot {
    fn participant(&self) -> ParticipantRef {
        parrot_ref()
    }

    fn should_reply(&self, _: &musonza_chat::Incoming) -> bool {
        true
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        Ok(Some(
            OutgoingMessage::text(format!("squawk {}", turn.message.body)).kind("bot"),
        ))
    }
}

fn app_with(echo: Echo) -> Application {
    common::configure()
        .with_services(move |app| {
            app.chat_bots().add(echo.clone()).add(Parrot);
        })
        .create()
}

fn app() -> Application {
    app_with(Echo::default())
}

async fn bodies(
    conversation: &Conversation,
    viewer: &ParticipantRef,
) -> laravel::Result<Vec<String>> {
    let mut messages = conversation
        .messages_for(viewer, MessagePage::latest(50))
        .await?;
    messages.reverse();

    Ok(messages.into_iter().map(|message| message.body).collect())
}

#[laravel::test(app = app)]
async fn a_bot_answers_direct_messages(app: Application) -> laravel::Result<()> {
    let bots = app.resolve::<Bots>().await;
    assert!(bots.is_bot(&echo_ref()));
    assert!(!bots.is_bot(&user(1)));

    let mut dm = Conversation::find_or_start_direct(&user(1), &echo_ref()).await?;
    dm.send(&user(1), "Hello").await?;

    assert_eq!(bodies(&dm, &user(1)).await?, ["Hello", "echo: Hello"]);

    Ok(())
}

#[laravel::test(app = app)]
async fn in_groups_a_bot_answers_only_when_mentioned(_app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(2), echo_ref()])
        .start()
        .await?;

    team.send(&user(1), "Morning all").await?;
    team.send(&user(2), "@echoes is not a mention").await?;
    team.send(&user(2), "Hey @Echo, you there?").await?;

    assert_eq!(
        bodies(&team, &user(1)).await?,
        [
            "Morning all",
            "@echoes is not a mention",
            "Hey @Echo, you there?",
            "echo: Hey @Echo, you there?"
        ]
    );

    Ok(())
}

fn app_encrypting() -> Application {
    common::configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .with_services(|app| {
            app.chat_bots().add(Echo::default());
        })
        .create()
}

#[laravel::test(app = app_encrypting)]
async fn bots_read_plain_text_when_messages_are_encrypted(
    _app: Application,
) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(2), echo_ref()])
        .start()
        .await?;

    team.send(&user(1), "Hey @echo, still there?").await?;

    assert_eq!(
        bodies(&team, &user(1)).await?,
        ["Hey @echo, still there?", "echo: Hey @echo, still there?"]
    );

    Ok(())
}

#[laravel::test(app = app)]
async fn bots_never_answer_bots(_app: Application) -> laravel::Result<()> {
    // Parrot answers everything and Echo is mentioned in Parrot's reply, yet
    // neither answers the other.
    let mut room = NewConversation::group([user(1), echo_ref(), parrot_ref()])
        .start()
        .await?;

    room.send(&user(1), "@echo hi").await?;

    let messages = bodies(&room, &user(1)).await?;
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0], "@echo hi");
    assert!(messages.contains(&"echo: @echo hi".to_owned()));
    assert!(messages.contains(&"squawk @echo hi".to_owned()));

    // A bot can still post on its own; that wakes nobody.
    room.send(&parrot_ref(), "@echo ping").await?;
    assert_eq!(bodies(&room, &user(1)).await?.len(), 4);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_bot_outside_the_conversation_is_not_asked(_app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(2)]).start().await?;

    team.send(&user(1), "@echo are you here?").await?;

    assert_eq!(bodies(&team, &user(1)).await?, ["@echo are you here?"]);

    Ok(())
}

static RECORDER: std::sync::LazyLock<Echo> = std::sync::LazyLock::new(Echo::default);

fn app_recording() -> Application {
    app_with(RECORDER.clone())
}

#[laravel::test(app = app_recording)]
async fn the_turn_carries_recent_history_oldest_first(_app: Application) -> laravel::Result<()> {
    let mut dm = Conversation::find_or_start_direct(&user(1), &echo_ref()).await?;

    for body in ["one", "two", "three"] {
        dm.send(&user(1), body).await?;
    }

    let seen = RECORDER.seen.lock().unwrap().clone();
    let last: Vec<_> = seen[2]
        .iter()
        .map(|line| (line.from_bot, line.body.as_str()))
        .collect();

    // History is capped at 3 messages, then the message being answered.
    assert_eq!(
        last,
        [
            (true, "echo: one"),
            (false, "two"),
            (true, "echo: two"),
            (false, "three")
        ]
    );
    assert_eq!(seen[2][3].sender, user(1));

    Ok(())
}

#[laravel::test(app = app)]
async fn replies_go_through_the_queue(_app: Application) -> laravel::Result<()> {
    let jobs = queue::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &echo_ref()).await?;

    let message = dm.send(&user(1), "Queued?").await?;

    jobs.assert_pushed_where::<ReplyAsBot>(|job| {
        job.message_id == message.id && job.bot == echo_ref()
    });
    assert_eq!(bodies(&dm, &user(1)).await?, ["Queued?"]);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn apps_without_bots_are_unaffected(app: Application) -> laravel::Result<()> {
    assert!(app.resolve::<Bots>().await.is_empty());

    let mut dm = Conversation::find_or_start_direct(&user(1), &echo_ref()).await?;
    dm.send(&user(1), "Anyone?").await?;

    assert_eq!(bodies(&dm, &user(1)).await?, ["Anyone?"]);

    Ok(())
}
