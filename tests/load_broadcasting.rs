//! Load tests for broadcasting: many messages at once, big groups, and a
//! slow or missing Reverb, through the real publish path (signed HTTP
//! requests to Reverb's events API), and when that path leaves a broadcast to
//! the queue.
//!
//! A small stand-in for Reverb's HTTP API runs in the test process. It
//! records every publish, refuses requests over 10,000 bytes as Reverb does,
//! and can answer slowly. Set `CHAT_LOAD_SCALE` (say
//! 10) for a heavier run; the default keeps CI quick. Each test prints its
//! timings, which `cargo test -- --nocapture` shows.

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use common::{HeaderGuard, User, create_jobs_table, user};
use futures_util::future::join_all;
use laravel::auth::Authenticate;
use laravel::db;
use laravel::testing::prelude::*;
use musonza_chat::NewConversation;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// Reverb's default `REVERB_MAX_REQUEST_SIZE`.
const MAX_REQUEST_BYTES: usize = 10_000;

/// One request to `POST /apps/{app}/events`.
#[derive(Clone, Debug)]
struct Publish {
    name: String,
    channels: Vec<String>,
    data: Value,
    socket_id: Option<String>,
    at: Instant,
}

#[derive(Default)]
struct Reverb {
    publishes: Mutex<HashMap<String, Vec<Publish>>>,
    delays: Mutex<HashMap<String, Duration>>,
}

impl Reverb {
    fn publishes(&self, app: &str) -> Vec<Publish> {
        self.publishes
            .lock()
            .unwrap()
            .get(app)
            .cloned()
            .unwrap_or_default()
    }

    fn named(&self, app: &str, name: &str) -> Vec<Publish> {
        self.publishes(app)
            .into_iter()
            .filter(|publish| publish.name == name)
            .collect()
    }
}

/// The stand-in Reverb's state, and the runtime its listeners run on, which
/// lives as long as the test binary.
fn server() -> &'static (tokio::runtime::Handle, Arc<Reverb>) {
    static SERVER: OnceLock<(tokio::runtime::Handle, Arc<Reverb>)> = OnceLock::new();

    SERVER.get_or_init(|| {
        let (sender, handle) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("a runtime");
            sender
                .send(runtime.handle().clone())
                .expect("a waiting test");
            runtime.block_on(std::future::pending::<()>());
        });

        (
            handle.recv().expect("a runtime"),
            Arc::new(Reverb::default()),
        )
    })
}

fn reverb() -> &'static Arc<Reverb> {
    &server().1
}

/// Starts a listener for one test and returns its port. Each test gets its
/// own port because the framework's HTTP client keeps connections in a
/// pool shared by the whole binary, and a pooled connection dies with the
/// test runtime that opened it.
fn listen() -> u16 {
    let (handle, state) = server();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    listener
        .set_nonblocking(true)
        .expect("a non-blocking socket");
    let port = listener.local_addr().expect("an address").port();
    let state = Arc::clone(state);

    handle.spawn(async move {
        let listener = TcpListener::from_std(listener).expect("a listener");
        loop {
            let (stream, _) = listener.accept().await.expect("a connection");
            tokio::spawn(serve(stream, Arc::clone(&state)));
        }
    });

    port
}

/// Answers keep-alive HTTP/1.1 requests on one connection.
async fn serve(stream: tokio::net::TcpStream, reverb: Arc<Reverb>) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);

    loop {
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).await.unwrap_or(0) == 0 {
            return;
        }

        let mut length = 0;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).await.unwrap_or(0) == 0 {
                return;
            }
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap_or(0);
            }
        }

        let mut body = vec![0; length];
        if reader.read_exact(&mut body).await.is_err() {
            return;
        }

        if length > MAX_REQUEST_BYTES {
            let refusal = "HTTP/1.1 413 Payload Too Large\r\ncontent-length: 0\r\n\r\n";
            if write.write_all(refusal.as_bytes()).await.is_err() {
                return;
            }
            continue;
        }

        // POST /apps/{app}/events?auth_key=...
        let app = request_line
            .split_whitespace()
            .nth(1)
            .and_then(|path| path.strip_prefix("/apps/"))
            .and_then(|path| path.split('/').next())
            .unwrap_or_default()
            .to_owned();
        let event: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let publish = Publish {
            name: event["name"].as_str().unwrap_or_default().to_owned(),
            channels: event["channels"]
                .as_array()
                .map(|channels| {
                    channels
                        .iter()
                        .filter_map(|channel| channel.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            data: event["data"]
                .as_str()
                .and_then(|data| serde_json::from_str(data).ok())
                .unwrap_or(Value::Null),
            socket_id: event["socket_id"].as_str().map(str::to_owned),
            at: Instant::now(),
        };

        let delay = reverb.delays.lock().unwrap().get(&app).copied();
        reverb
            .publishes
            .lock()
            .unwrap()
            .entry(app)
            .or_default()
            .push(publish);
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }

        let response =
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}";
        if write.write_all(response.as_bytes()).await.is_err() {
            return;
        }
    }
}

/// How many times bigger than the CI default to make each test.
fn scale() -> usize {
    std::env::var("CHAT_LOAD_SCALE")
        .ok()
        .and_then(|scale| scale.parse().ok())
        .filter(|scale| *scale > 0)
        .unwrap_or(1)
}

/// An app that publishes to the stand-in Reverb as Reverb app `app`, with
/// each publish taking `delay`.
fn configure(app: &str, delay: Option<Duration>) -> laravel::foundation::ApplicationBuilder {
    let reverb = reverb();
    let port = listen();
    if let Some(delay) = delay {
        reverb.delays.lock().unwrap().insert(app.to_owned(), delay);
    }

    common::configure()
        .with_env("BROADCAST_CONNECTION", "reverb")
        .with_env("REVERB_APP_ID", app)
        .with_env("REVERB_APP_KEY", "load-key")
        .with_env("REVERB_APP_SECRET", "load-secret")
        .with_env("REVERB_HOST", "127.0.0.1")
        .with_env("REVERB_PORT", port.to_string())
        .with_env("REVERB_SCHEME", "http")
        .with_services(|app| {
            app.instance(HeaderGuard);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .prefix("/chat")
                    .group(|route| {
                        musonza_chat::http::routes::<User>(route);
                    });
            });
        })
}

fn burst_app() -> Application {
    configure("load-burst", None).create()
}

fn big_group_app() -> Application {
    configure("load-big-group", Some(Duration::from_millis(20))).create()
}

fn slow_reverb_app() -> Application {
    configure("load-slow", Some(Duration::from_millis(50))).create()
}

fn in_turn_app() -> Application {
    configure("load-in-turn", Some(Duration::from_millis(50))).create()
}

fn reverb_down_app() -> Application {
    configure("load-down", None)
        // Nothing listens on port 1, so every publish is refused.
        .with_env("REVERB_PORT", "1")
        .create()
}

fn worker_app() -> Application {
    configure("load-worker", None)
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

fn broadcast_queue_app() -> Application {
    configure("load-broadcast-queue", None)
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("BROADCAST_QUEUE", "broadcasts")
        .create()
}

fn broadcast_connection_app() -> Application {
    configure("load-broadcast-connection", None)
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("BROADCAST_QUEUE_CONNECTION", "database")
        .create()
}

fn worker_down_app() -> Application {
    configure("load-worker-down", None)
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("REVERB_PORT", "1")
        .create()
}

fn worker_hanging_app() -> Application {
    configure("load-worker-hanging", Some(Duration::from_secs(9)))
        .with_env("QUEUE_CONNECTION", "database")
        .create()
}

fn long_app() -> Application {
    configure("load-long", None).create()
}

fn long_encrypted_app() -> Application {
    configure("load-long-encrypted", None)
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

fn no_limit_app() -> Application {
    configure("load-no-limit", None)
        .with_env("CHAT_BROADCAST_MAX_BYTES", "0")
        .create()
}

/// Sends messages around and over what Reverb accepts, and checks that each
/// is heard, whole or marked `truncated`.
async fn send_long_messages(app: &Application, reverb_app: &str) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let path = format!("/api/chat/conversations/{}/messages", group.id);
    // Quotes, line breaks and `\u{1}` grow when they are written as JSON.
    let bodies = [
        ("x".repeat(9_000), false),
        ("x".repeat(9_900), true),
        ("x".repeat(30_000), true),
        ("\"\n.".repeat(400), false),
        ("\"\n.".repeat(5_000), true),
        ("\u{1}".repeat(5_000), true),
        ("é🎉".repeat(5_000), true),
    ];

    for (body, truncated) in bodies {
        let id = app
            .post(&path)
            .acting_as(&User { id: 1 })
            .json(json!({ "body": body, "data": { "kept": true } }))
            .await
            .assert_created()
            .assert_nothing_reported()
            .json()["id"]
            .clone();

        let sent = reverb().named(reverb_app, "MessageSent");
        let event = &sent.last().expect("a publish").data;
        assert_eq!(event["message_id"], id);
        assert_eq!(event["message"]["id"], id);
        let heard = event["message"]["body"].as_str().expect("a body");
        if truncated {
            assert_eq!(event["truncated"], true);
            assert_eq!(event["message"]["data"], Value::Null);
            assert!(heard == body.chars().take(1_000).collect::<String>());
        } else {
            assert_eq!(event.get("truncated"), None);
            assert_eq!(event["message"]["data"], json!({ "kept": true }));
            assert!(heard == body);
        }
    }

    // An edit that makes a message long is heard too.
    let id = reverb().named(reverb_app, "MessageSent")[0].data["message_id"].clone();
    app.patch(format!("{path}/{id}"))
        .acting_as(&User { id: 1 })
        .json(json!({ "body": "y".repeat(20_000) }))
        .await
        .assert_successful()
        .assert_nothing_reported();
    let edited = reverb().named(reverb_app, "MessageEdited");
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].data["message_id"], id);
    assert!(edited[0].data.get("message").is_none(), "clients load it");

    Ok(())
}

#[laravel::test(app = long_app)]
async fn long_messages_are_heard_shortened(app: Application) -> laravel::Result<()> {
    send_long_messages(&app, "load-long").await
}

#[laravel::test(app = long_encrypted_app)]
async fn long_encrypted_messages_are_heard_shortened(app: Application) -> laravel::Result<()> {
    send_long_messages(&app, "load-long-encrypted").await
}

#[laravel::test(app = long_app)]
async fn large_conversation_data_is_left_out(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1)])
        .created_by(&user(1))
        .start()
        .await?;

    app.patch(format!("/api/chat/conversations/{}", group.id))
        .acting_as(&User { id: 1 })
        .json(json!({ "name": "Renamed", "data": { "notes": "x".repeat(12_000) } }))
        .await
        .assert_successful()
        .assert_nothing_reported();

    let updated = reverb().named("load-long", "ConversationUpdated");
    let event = &updated.last().expect("a publish").data;
    assert_eq!(event["name"], "Renamed");
    assert_eq!(event["data"], Value::Null);
    assert_eq!(event["truncated"], true);

    Ok(())
}

#[laravel::test(app = no_limit_app)]
async fn without_a_limit_nothing_is_shortened(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;

    // The stand-in has a limit of its own, so this one is refused.
    app.post(format!("/api/chat/conversations/{}/messages", group.id))
        .acting_as(&User { id: 1 })
        .json(json!({ "body": "x".repeat(20_000) }))
        .await
        .assert_created()
        .assert_reported::<laravel::http::client::Error>();

    Ok(())
}

#[laravel::test(app = burst_app)]
async fn a_burst_of_messages_publishes_each_once(app: Application) -> laravel::Result<()> {
    let (members, messages, at_once) = (50i64, 200 * scale(), 20);
    let group = NewConversation::group((1..=members).map(user))
        .start()
        .await?;
    let path = format!("/api/chat/conversations/{}/messages", group.id);
    let started = Instant::now();

    let mut sent = HashSet::new();
    for batch in (0..messages).collect::<Vec<_>>().chunks(at_once) {
        let responses = join_all(batch.iter().map(|index| {
            let sender = User {
                id: (*index as i64 % members) + 1,
            };
            app.post(&path)
                .acting_as(&sender)
                .header("x-socket-id", format!("1234.{index}"))
                .json(json!({ "body": format!("message {index}") }))
                .into_future()
        }))
        .await;

        for response in responses {
            response.assert_created().assert_nothing_reported();
            sent.insert(response.json()["id"].as_i64().expect("an id"));
        }
    }
    let elapsed = started.elapsed();

    let published = reverb().named("load-burst", "MessageSent");
    let channel = format!("private-chat.conversations.{}.0", group.id);
    let ids: Vec<i64> = published
        .iter()
        .map(|publish| publish.data["message"]["id"].as_i64().expect("an id"))
        .collect();

    assert_eq!(published.len(), messages, "one publish per message");
    assert_eq!(ids.iter().copied().collect::<HashSet<_>>(), sent);
    assert!(
        published
            .iter()
            .all(|publish| publish.channels == [channel.clone()])
    );
    assert!(
        published.iter().all(|publish| publish
            .socket_id
            .as_deref()
            .is_some_and(|socket| socket.starts_with("1234."))),
        "the sending tab is left out of every publish"
    );
    assert!(
        ids.is_sorted(),
        "published in the order of their ids: {ids:?}"
    );
    eprintln!(
        "{messages} messages to {members} members in {elapsed:?} ({:.0}/s)",
        messages as f64 / elapsed.as_secs_f64()
    );

    Ok(())
}

#[laravel::test(app = big_group_app)]
async fn adding_hundreds_of_members_takes_a_few_publishes(app: Application) -> laravel::Result<()> {
    let added = 300;
    let group = NewConversation::group([user(1)])
        .created_by(&user(1))
        .start()
        .await?;
    let before = reverb().publishes("load-big-group").len();
    let started = Instant::now();

    app.post(format!("/api/chat/conversations/{}/participants", group.id))
        .acting_as(&User { id: 1 })
        .json(json!({ "participant_ids": (2..2 + added).collect::<Vec<i64>>() }))
        .await
        .assert_successful()
        .assert_nothing_reported();
    let elapsed = started.elapsed();

    let joined: Vec<Publish> = reverb().publishes("load-big-group")[before..]
        .iter()
        .filter(|publish| publish.name == "ParticipantsJoined")
        .cloned()
        .collect();
    let channels: HashSet<&String> = joined
        .iter()
        .flat_map(|publish| &publish.channels)
        .collect();
    eprintln!(
        "{added} members added with {} publishes in {elapsed:?}",
        joined.len()
    );

    // The conversation's channel hears each part. Each new member's own
    // channel hears once, from the part that names them, at most 100
    // channels to a request as Reverb allows.
    assert_eq!(channels.len(), added as usize + 1);
    assert_eq!(
        joined
            .iter()
            .map(|publish| publish.channels.len())
            .sum::<usize>(),
        added as usize + joined.len()
    );
    let named: HashSet<String> = joined
        .iter()
        .flat_map(|publish| {
            let people = publish.data["participants"].as_array().expect("people");
            assert_eq!(people.len() + 1, publish.channels.len());
            people.iter().map(|who| {
                let channel = format!(
                    "private-chat.participants.user.{}",
                    who["id"].as_str().unwrap()
                );
                assert!(publish.channels.contains(&channel));
                channel
            })
        })
        .collect();
    assert_eq!(named.len(), added as usize);
    assert!(joined.iter().all(|publish| publish.channels.len() <= 100));
    assert!(
        joined.len() <= (added as usize + 1).div_ceil(100),
        "{} publishes for {} channels",
        joined.len(),
        added + 1
    );
    // Four publishes at 20 ms each, with room for a slow CI machine.
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");

    Ok(())
}

#[laravel::test(app = slow_reverb_app)]
async fn a_slow_reverb_slows_sends_but_loses_nothing(app: Application) -> laravel::Result<()> {
    let messages = 20 * scale();
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let path = format!("/api/chat/conversations/{}/messages", group.id);
    let started = Instant::now();

    let responses = join_all((0..messages).map(|index| {
        app.post(&path)
            .acting_as(&User { id: 1 })
            .json(json!({ "body": format!("slow {index}") }))
            .into_future()
    }))
    .await;
    for response in responses {
        response.assert_created().assert_nothing_reported();
    }
    let elapsed = started.elapsed();

    assert_eq!(reverb().named("load-slow", "MessageSent").len(), messages);
    eprintln!("{messages} sends at 50 ms per publish in {elapsed:?}");

    Ok(())
}

#[laravel::test(app = in_turn_app)]
async fn each_message_waits_for_the_one_before(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    let path = format!("/api/chat/conversations/{}/messages", group.id);

    let responses = join_all((0..8).map(|index| {
        app.post(&path)
            .acting_as(&User { id: 1 })
            .json(json!({ "body": format!("at once {index}") }))
            .into_future()
    }))
    .await;
    for response in responses {
        response.assert_created().assert_nothing_reported();
    }

    let sent = reverb().named("load-in-turn", "MessageSent");
    assert_eq!(sent.len(), 8);
    assert!(sent.is_sorted_by_key(|publish| publish.data["message_id"].as_i64()));
    // Reverb takes 50 ms to answer, so none was sent before it had the last.
    assert!(
        sent.windows(2)
            .all(|pair| pair[1].at - pair[0].at >= Duration::from_millis(50))
    );

    Ok(())
}

#[laravel::test(app = reverb_down_app)]
async fn an_outage_under_load_fails_no_request(app: Application) -> laravel::Result<()> {
    // Tests share one database connection, and a request waits at most five
    // seconds for it, so more at once would time out there instead.
    let (messages, at_once, added) = (50 * scale(), 50, 300);
    let group = NewConversation::group([user(1), user(2)])
        .created_by(&user(1))
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", group.id);
    let started = Instant::now();

    for batch in (0..messages).collect::<Vec<_>>().chunks(at_once) {
        let responses = join_all(batch.iter().map(|index| {
            app.post(format!("{base}/messages"))
                .acting_as(&User { id: 2 })
                .json(json!({ "body": format!("into the void {index}") }))
                .into_future()
        }))
        .await;
        for response in responses {
            response.assert_created();
        }
    }

    app.post(format!("{base}/participants"))
        .acting_as(&User { id: 1 })
        .json(json!({ "participant_ids": (3..3 + added).collect::<Vec<i64>>() }))
        .await
        .assert_successful();
    let elapsed = started.elapsed();

    eprintln!("{messages} sends and {added} members added with Reverb down in {elapsed:?}");
    // A refused connection fails fast; one attempt per event keeps an
    // outage from multiplying by group size.
    let limit = Duration::from_secs(20.max(4 * scale() as u64));
    assert!(elapsed < limit, "took {elapsed:?}");

    Ok(())
}

/// How many broadcasts wait for a worker to publish them.
///
/// In tests the framework sends jobs for any queue to the default one, so
/// the table also gets the jobs that dispatch an event to its listeners
/// only. Those are for the `discard` connection, and run inline in an app.
#[expect(clippy::disallowed_methods, reason = "the app's own table")]
async fn queued() -> laravel::Result<usize> {
    let payloads: Vec<String> = db::table("jobs").pluck("payload").await?;

    Ok(payloads
        .iter()
        .filter(|payload| !payload.contains("discard"))
        .count())
}

#[laravel::test(app = worker_app)]
async fn broadcasts_do_not_wait_for_a_worker(app: Application) -> laravel::Result<()> {
    create_jobs_table().await?;
    let mut group = NewConversation::group([user(1), user(2)]).start().await?;

    app.post(format!("/api/chat/conversations/{}/messages", group.id))
        .acting_as(&User { id: 1 })
        .header("x-socket-id", "123.456")
        .json(json!({ "body": "Now" }))
        .await
        .assert_created()
        .assert_nothing_reported();
    group.send(&user(2), "And now").await?;

    let sent = reverb().named("load-worker", "MessageSent");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].socket_id.as_deref(), Some("123.456"));
    assert_eq!(sent[1].data["message"]["body"], "And now");
    assert_eq!(queued().await?, 0);

    Ok(())
}

#[laravel::test(app = broadcast_queue_app)]
async fn a_queue_for_broadcasts_is_used(_app: Application) -> laravel::Result<()> {
    create_jobs_table().await?;
    NewConversation::group([user(1), user(2)]).start().await?;

    assert_eq!(queued().await?, 1);
    assert!(reverb().publishes("load-broadcast-queue").is_empty());

    Ok(())
}

fn late_app() -> Application {
    configure("load-late", None)
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("BROADCAST_QUEUE", "broadcasts")
        .create()
}

#[laravel::test(app = late_app)]
async fn late_broadcasts_reach_only_who_was_there(app: Application) -> laravel::Result<()> {
    create_jobs_table().await?;
    let mut group = NewConversation::group([user(1), user(2)]).start().await?;
    let id = group.id;
    let on = |version: i64| format!("private-chat.conversations.{id}.{version}");

    // All of it waits for a worker, while people come and go.
    group.send(&user(1), "Bob is here").await?;
    group.remove_participants(&[user(2)]).await?;
    let mut message = group.send(&user(1), "Bob is gone").await?;
    group.add_participants(&[user(3)]).await?;
    message.edit(&user(1), "Before Carol").await?;
    group.send(&user(1), "Carol is here").await?;
    assert!(reverb().publishes("load-late").is_empty());

    app.command("queue:work --queue=broadcasts,default --stop-when-empty")
        .await
        .assert_successful();

    let sent: Vec<_> = reverb()
        .named("load-late", "MessageSent")
        .into_iter()
        .map(|sent| (sent.channels, sent.data["message"]["body"].clone()))
        .collect();
    assert_eq!(
        sent,
        [
            (vec![on(0)], json!("Bob is here")),
            (vec![on(1)], json!("Bob is gone")),
            (vec![on(2)], json!("Carol is here")),
        ]
    );
    let edited = reverb().named("load-late", "MessageEdited");
    assert_eq!(edited[0].channels, [on(2)]);
    assert_eq!(
        edited[0].data,
        json!({ "conversation_id": id, "message_id": message.id })
    );

    // Each move is told where the members still are.
    let left = &reverb().named("load-late", "ParticipantsLeft")[0];
    assert!(left.channels.contains(&on(0)) && left.data["channel_version"] == 1);
    let joined = &reverb().named("load-late", "ParticipantsJoined")[1];
    assert!(joined.channels.contains(&on(1)) && joined.data["channel_version"] == 2);

    Ok(())
}

#[laravel::test(app = broadcast_connection_app)]
async fn a_queue_connection_for_broadcasts_is_used(_app: Application) -> laravel::Result<()> {
    create_jobs_table().await?;
    NewConversation::group([user(1), user(2)]).start().await?;

    assert_eq!(queued().await?, 1);
    assert!(reverb().publishes("load-broadcast-connection").is_empty());

    Ok(())
}

#[laravel::test(app = worker_down_app)]
async fn broadcasts_that_fail_are_left_to_the_queue(app: Application) -> laravel::Result<()> {
    create_jobs_table().await?;
    // Everyone's own channel hears about the group, in four requests. The
    // rest aren't tried once one has failed.
    let group = NewConversation::group((1..=350).map(user)).start().await?;
    assert_eq!(queued().await?, 4);

    app.post(format!("/api/chat/conversations/{}/messages", group.id))
        .acting_as(&User { id: 1 })
        .json(json!({ "body": "Later, then" }))
        .await
        .assert_created()
        .assert_nothing_reported();
    assert_eq!(queued().await?, 5);

    Ok(())
}

#[laravel::test(app = worker_hanging_app)]
async fn a_hanging_reverb_is_left_to_the_queue(_app: Application) -> laravel::Result<()> {
    create_jobs_table().await?;
    let started = Instant::now();
    NewConversation::group([user(1), user(2)]).start().await?;

    assert_eq!(queued().await?, 1);
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(6), "took {elapsed:?}");

    Ok(())
}
