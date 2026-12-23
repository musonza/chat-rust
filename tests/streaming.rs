mod common;

use common::user;
use laravel::broadcast;
use laravel::foundation::Application;
use musonza_chat::{
    Bot, BotTurn, Conversation, MessagePage, OutgoingMessage, ParticipantRef, RegistersBots,
};
use serde_json::{Value, json};

fn writer_ref() -> ParticipantRef {
    ParticipantRef::new("bot", 10)
}

fn shy_ref() -> ParticipantRef {
    ParticipantRef::new("bot", 11)
}

fn broken_ref() -> ParticipantRef {
    ParticipantRef::new("bot", 12)
}

fn rambler_ref() -> ParticipantRef {
    ParticipantRef::new("bot", 13)
}

fn long_answer() -> String {
    "naïve \"quotes\"\n".repeat(1_500) + "."
}

/// Streams its answer a word at a time, with a status line in between.
struct Writer;

impl Bot for Writer {
    fn participant(&self) -> ParticipantRef {
        writer_ref()
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        let mut stream = turn.stream().await;
        stream.status("Thinking…").await;

        for word in ["Hello", ", ", "world", "!"] {
            stream.push(word).await;
        }
        assert_eq!(stream.text(), "Hello, world!");

        Ok(Some(stream.finish().await))
    }
}

/// Streams a long answer in one piece.
struct Rambler;

impl Bot for Rambler {
    fn participant(&self) -> ParticipantRef {
        rambler_ref()
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        let mut stream = turn.stream().await;
        stream.push(long_answer()).await;

        Ok(Some(stream.finish().await))
    }
}

/// Starts streaming, then thinks better of it.
struct Shy;

impl Bot for Shy {
    fn participant(&self) -> ParticipantRef {
        shy_ref()
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        let mut stream = turn.stream().await;
        stream.push("Well…").await;

        Ok(None)
    }
}

/// Starts streaming, then fails.
struct Broken;

impl Bot for Broken {
    fn participant(&self) -> ParticipantRef {
        broken_ref()
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        let mut stream = turn.stream().await;
        stream.push("Let me").await;

        Err(laravel::abort_with(500, "the model went away"))
    }
}

fn app() -> Application {
    common::configure()
        .with_services(|app| {
            app.chat_bots()
                .add(Writer)
                .add(Rambler)
                .add(Shy)
                .add(Broken);
        })
        .create()
}

fn logging(encrypt: &str) -> Application {
    common::configure()
        .with_env("BROADCAST_CONNECTION", "log")
        .with_env("CHAT_ENCRYPT_MESSAGES", encrypt)
        .with_services(|app| {
            app.chat_bots().add(Writer);
        })
        .create()
}

fn logging_encrypted() -> Application {
    logging("true")
}

fn logging_plain() -> Application {
    logging("false")
}

/// The names of the broadcasts written to the log with a message's text,
/// after a message, the bot's streamed answer, and an edit.
async fn logged_with_text() -> laravel::Result<Vec<&'static str>> {
    let broadcasts = broadcast::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &writer_ref()).await?;
    let mut question = dm.send(&user(1), "Say hello").await?;
    question.edit(&user(1), "Say hello again").await?;
    assert_eq!(broadcasts.broadcast_named("MessageEdited").len(), 1);

    Ok([
        "MessageSent",
        "MessageEdited",
        "BotReplyStarted",
        "BotReplyStatus",
        "BotReplyDelta",
        "BotReplyEnded",
    ]
    .into_iter()
    .filter(|name| {
        let payloads = json!(payloads(&broadcasts, name)).to_string();
        payloads.contains("hello") || payloads.contains("Hello")
    })
    .collect())
}

#[laravel::test(app = logging_encrypted)]
async fn encrypted_text_stays_out_of_the_log(_app: Application) -> laravel::Result<()> {
    assert!(logged_with_text().await?.is_empty());

    Ok(())
}

#[laravel::test(app = logging_plain)]
async fn text_that_is_not_encrypted_is_logged(_app: Application) -> laravel::Result<()> {
    assert_eq!(
        logged_with_text().await?,
        ["MessageSent", "BotReplyDelta", "BotReplyEnded"]
    );

    Ok(())
}

fn payloads(broadcasts: &broadcast::BroadcastFake, name: &str) -> Vec<Value> {
    broadcasts
        .broadcast_named(name)
        .into_iter()
        .map(|record| record.payload)
        .collect()
}

#[laravel::test(app = app)]
async fn a_streamed_reply_reaches_the_conversation_as_it_is_written(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &writer_ref()).await?;
    let question = dm.send(&user(1), "Say hello").await?;
    let channel = format!("private-chat.conversations.{}.0", dm.id);

    let started = broadcasts.broadcast_named("BotReplyStarted");
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].channels, [channel]);
    let stream_id = started[0].payload["stream_id"].as_str().unwrap().to_owned();
    assert_eq!(started[0].payload["reply_to"], question.id);
    assert_eq!(started[0].payload["bot"]["kind"], "bot");

    let status = payloads(&broadcasts, "BotReplyStatus");
    assert_eq!(status.len(), 1);
    assert_eq!(status[0]["status"], "Thinking…");

    // Pushes are batched, so there may be fewer deltas than pushes, but in
    // order they spell out the whole reply.
    let deltas = payloads(&broadcasts, "BotReplyDelta");
    assert!(!deltas.is_empty());
    let seqs: Vec<u64> = deltas.iter().map(|d| d["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs, (1..=deltas.len() as u64).collect::<Vec<_>>());
    let text: String = deltas
        .iter()
        .map(|d| d["delta"].as_str().unwrap())
        .collect();
    assert_eq!(text, "Hello, world!");
    assert!(deltas.iter().all(|d| d["stream_id"] == stream_id.as_str()));

    // The finished reply is saved once, and the end of the stream carries it.
    let page = dm.messages_for(&user(1), MessagePage::latest(10)).await?;
    assert_eq!(page[0].body, "Hello, world!");
    assert_eq!(page[0].sender(), writer_ref());

    let ended = payloads(&broadcasts, "BotReplyEnded");
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0]["stream_id"], stream_id.as_str());
    assert_eq!(ended[0]["message"]["id"], page[0].id);
    assert_eq!(ended[0]["message"]["body"], "Hello, world!");

    Ok(())
}

#[laravel::test(app = app)]
async fn a_stream_that_sends_nothing_still_ends(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &shy_ref()).await?;
    dm.send(&user(1), "Anything to add?").await?;

    let ended = payloads(&broadcasts, "BotReplyEnded");
    assert_eq!(ended.len(), 1);
    assert!(ended[0]["message"].is_null());

    let page = dm.messages_for(&user(1), MessagePage::latest(10)).await?;
    assert_eq!(page.len(), 1);

    Ok(())
}

#[laravel::test(app = app)]
async fn a_failed_stream_ends_so_pages_drop_the_preview(_app: Application) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &broken_ref()).await?;
    // The job fails on the sync queue; the sender's message is saved either way.
    let _ = dm.send(&user(1), "Hello?").await;

    let ended = payloads(&broadcasts, "BotReplyEnded");
    assert!(!ended.is_empty());
    assert!(ended.iter().all(|end| end["message"].is_null()));

    // Each try streams under its own id, so a retry never appends to the
    // preview of the try that failed.
    let started: Vec<String> = payloads(&broadcasts, "BotReplyStarted")
        .iter()
        .map(|s| s["stream_id"].as_str().unwrap().to_owned())
        .collect();
    let mut unique = started.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(started.len(), unique.len());

    Ok(())
}

#[laravel::test(app = app_without_broadcasting)]
async fn streams_stay_quiet_when_chat_broadcasting_is_off(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &writer_ref()).await?;
    dm.send(&user(1), "Say hello").await?;

    assert!(broadcasts.broadcast_named("BotReplyStarted").is_empty());
    assert!(broadcasts.broadcast_named("BotReplyDelta").is_empty());

    // The reply is still saved.
    let page = dm.messages_for(&user(1), MessagePage::latest(10)).await?;
    assert_eq!(page[0].body, "Hello, world!");

    Ok(())
}

fn app_without_broadcasting() -> Application {
    common::configure()
        .with_env("CHAT_BROADCAST", "false")
        .with_services(|app| {
            app.chat_bots().add(Writer);
        })
        .create()
}

#[laravel::test(app = app)]
async fn a_long_reply_is_streamed_in_pieces_reverb_accepts(
    _app: Application,
) -> laravel::Result<()> {
    let broadcasts = broadcast::fake();
    let mut dm = Conversation::find_or_start_direct(&user(1), &rambler_ref()).await?;
    dm.send(&user(1), "Tell me everything").await?;

    let deltas = payloads(&broadcasts, "BotReplyDelta");
    let text: String = deltas
        .iter()
        .map(|d| d["delta"].as_str().unwrap())
        .collect();
    assert!(text == long_answer());
    let seqs: Vec<u64> = deltas.iter().map(|d| d["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs, (1..=deltas.len() as u64).collect::<Vec<_>>());

    let ended = payloads(&broadcasts, "BotReplyEnded");
    assert_eq!(ended[0]["truncated"], true);
    let start = ended[0]["message"]["body"].as_str().unwrap();
    assert!(!start.is_empty() && long_answer().starts_with(start));

    // Each payload is a JSON string inside the request to Reverb.
    for payload in deltas.iter().chain(&ended) {
        let request = json!({ "data": payload.to_string() }).to_string();
        assert!(request.len() < 9_500, "{}", request.len());
    }

    Ok(())
}
