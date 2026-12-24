use std::collections::BTreeMap;
use std::sync::LazyLock;

use anthropic::transport::mock::MockHttpClient;
use anthropic::types::beta::messages::BetaMessage;
use app::chat::sample::make_copy;
use app::chat::{Ada, Claude};
use app::models::{DemoCopy, SentEmail, User};
use laravel::queue;
use laravel::testing::prelude::*;
use musonza_chat::{Mention, Message, MessagePin, Participant, RegistersBots};
use serde_json::Value;

fn private() -> Application {
    app::testing::configure()
        .with_env("DEMO_PRIVATE_COPIES", "true")
        .with_env("DEMO_COPIES_PER_HOUR", "3")
        .with_env("DEMO_CLAUDE_PER_COPY", "1")
        .create()
}

async fn people(app: &Application) -> laravel::Result<(DemoCopy, Vec<User>)> {
    app.seed(app::seeders::database).await;
    make_copy().await
}

/// What a chat screen shows someone: each conversation, its members, unread
/// counts, and messages with everything on them, without ids and times.
async fn seen_by(app: &Application, user: &User) -> Vec<Value> {
    let mut chats = Vec::new();
    let inbox = app.get("/api/chat/conversations").acting_as(user).await.json();
    for entry in inbox.as_array().unwrap() {
        let id = &entry["conversation"]["id"];
        let base = format!("/api/chat/conversations/{id}");
        let messages = app.get(format!("{base}/messages")).acting_as(user).await.json();
        let messages = messages.as_array().unwrap().clone();
        let body_of = |id: &Value| messages.iter().find(|m| &m["id"] == id).map(|m| m["body"].clone());
        let pins = app.get(format!("{base}/pins")).acting_as(user).await.json();

        chats.push(json!({
            "name": entry["conversation"]["name"],
            "private": entry["conversation"]["private"],
            "direct": entry["conversation"]["direct_key"].is_string(),
            "last": body_of(&entry["conversation"]["last_message_id"]),
            "unread": entry["unread_count"],
            "mentions": entry["unread_mention_count"],
            "members": entry["participants"].as_array().unwrap().iter()
                .map(|p| json!([p["details"]["name"], p["details"]["bot"], p["role"], body_of(&p["last_read_message_id"])]))
                .collect::<Vec<_>>(),
            "pins": pins.as_array().unwrap().iter().map(|m| m["body"].clone()).collect::<Vec<_>>(),
            "messages": messages.iter().map(|m| json!([
                m["sender_details"]["name"], m["type"], m["body"], m["data"], m["reply_count"], body_of(&m["reply_to_id"]),
            ])).collect::<Vec<_>>(),
        }));
    }
    chats.sort_by_key(|chat| chat.to_string());
    chats
}

#[laravel::test(app = private)]
async fn a_copy_shows_what_the_seeder_makes(app: Application) -> laravel::Result<()> {
    let (copy, own) = people(&app).await?;
    let shared = User::query()
        .filter(User::in_copy(None))
        .order_by(User::id)
        .get()
        .await?;
    assert_eq!((shared.len(), own.len()), (4, 4));

    for (shared, own) in shared.iter().zip(&own) {
        assert_eq!(own.name, shared.name);
        assert_eq!(own.demo_copy_id, Some(copy.id));
        assert_eq!(own.shown_email(), shared.email);
        let expected = seen_by(&app, shared).await;
        assert!(!expected.is_empty());
        assert_eq!(seen_by(&app, own).await, expected, "{}", own.name);
    }

    // Each has half of everything, and the same details with each membership.
    assert_eq!(Message::query().count().await?, 2 * 9);
    assert_eq!(Mention::query().count().await?, 2);
    assert_eq!(MessagePin::query().count().await?, 2);
    let mut kept: BTreeMap<Option<String>, u32> = BTreeMap::new();
    for member in Participant::query().get().await? {
        assert_eq!(member.meta_refreshed_at.is_some(), member.meta.is_some());
        let name = member.meta.map(|meta| meta["name"].to_string());
        *kept.entry(name).or_default() += 1;
    }
    assert!(kept.values().all(|count| count % 2 == 0), "{kept:?}");

    Ok(())
}

#[laravel::test(app = private)]
async fn making_a_copy_queues_nothing(app: Application) -> laravel::Result<()> {
    app.seed(app::seeders::database).await;
    let emails = SentEmail::query().count().await?;
    let queue = queue::fake();
    let events = laravel::event::fake();

    make_copy().await?;

    queue.assert_nothing_pushed();
    events.assert_nothing_dispatched();
    assert_eq!(SentEmail::query().count().await?, emails);

    Ok(())
}

#[laravel::test(app = private)]
async fn looking_at_the_sign_in_page_makes_no_copy_and_picking_someone_does(app: Application) -> laravel::Result<()> {
    app.seed(app::seeders::database).await;

    app.get("/login").await.assert_ok().assert_see("Alice Moyo");
    assert_eq!(DemoCopy::query().count().await?, 0);

    let first = app.post("/copies/alice").await;
    first.assert_redirect_to("/chat");
    let copy = DemoCopy::query().first_or_fail().await?;
    app.get("/chat")
        .with_cookies_from(&first)
        .await
        .assert_ok()
        .assert_see(&copy.code);

    // Another visitor gets another copy; the same one keeps theirs.
    app.post("/copies/alice").await.assert_redirect_to("/chat");
    app.post("/copies/bob")
        .cookie(DemoCopy::COOKIE, &copy.code)
        .await
        .assert_redirect_to("/chat");
    assert_eq!(DemoCopy::query().count().await?, 2);

    app.post("/copies/mallory").await.assert_not_found();

    Ok(())
}

#[laravel::test(app = private)]
async fn the_link_opens_the_same_copy_in_another_browser(app: Application) -> laravel::Result<()> {
    let (copy, own) = people(&app).await?;

    let joined = app.get(format!("/join/{}", copy.code)).await;
    joined
        .assert_redirect_to("/login")
        .assert_cookie(DemoCopy::COOKIE, &copy.code);
    app.get("/login")
        .with_cookies_from(&joined)
        .await
        .assert_see(&format!("login\\/{}", own[1].id));
    app.post(format!("/login/{}", own[1].id))
        .with_cookies_from(&joined)
        .await
        .assert_redirect_to("/chat");

    // The same browser is already someone, and stays who they are.
    app.get(format!("/join/{}", copy.code))
        .acting_as(&own[0])
        .await
        .assert_redirect_to("/chat");

    // Someone in another copy moves to this one.
    let (_, others) = make_copy().await?;
    app.get(format!("/join/{}", copy.code))
        .acting_as(&others[0])
        .await
        .assert_redirect_to("/login")
        .assert_cookie(DemoCopy::COOKIE, &copy.code);

    Ok(())
}

#[laravel::test(app = private)]
async fn an_old_link_or_cookie_leads_to_a_fresh_start(app: Application) -> laravel::Result<()> {
    let (copy, own) = people(&app).await?;
    DemoCopy::query().delete().await?;
    assert_eq!(User::query().filter(User::in_copy(Some(copy.id))).count().await?, 0);
    let (new, _) = make_copy().await?;

    let link = app.get(format!("/join/{}", copy.code)).await;
    link.assert_redirect_to("/login")
        .assert_cookie_missing(DemoCopy::COOKIE);
    app.get("/login")
        .with_cookies_from(&link)
        .await
        .assert_see("That link no longer works");

    app.post(format!("/login/{}", own[0].id))
        .cookie(DemoCopy::COOKIE, &copy.code)
        .await
        .assert_redirect_to("/login");
    app.post("/copies/alice")
        .cookie(DemoCopy::COOKIE, &copy.code)
        .await
        .assert_redirect_to("/chat");
    // Not the copy someone else has made since.
    let last = DemoCopy::query().order_by(DemoCopy::id.desc()).first_or_fail().await?;
    assert_ne!(last.id, new.id);
    assert_eq!(DemoCopy::query().count().await?, 2);

    Ok(())
}

#[laravel::test(app = private)]
async fn nobody_reaches_into_another_copy(app: Application) -> laravel::Result<()> {
    let (copy, own) = people(&app).await?;
    let (_, others) = make_copy().await?;
    let shared = User::query()
        .filter(User::in_copy(None))
        .order_by(User::id)
        .get()
        .await?;
    let me = &own[0];

    for stranger in [&others[1], &shared[1]] {
        // Signing in as them.
        app.post(format!("/login/{}", stranger.id))
            .cookie(DemoCopy::COOKIE, &copy.code)
            .await
            .assert_redirect_to("/login")
            .assert_guest();

        // Messaging them, alone or in a group, or adding them to one.
        for people in [json!([stranger.id]), json!([own[1].id, stranger.id])] {
            app.post("/api/chat/conversations")
                .acting_as(me)
                .json(json!({ "participant_ids": people, "direct": people.as_array().unwrap().len() == 1 }))
                .await
                .assert_forbidden();
        }
        let team = app.get("/api/chat/conversations").acting_as(me).await.json();
        let team = team
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["conversation"]["name"] == "Launch team")
            .unwrap()["conversation"]["id"]
            .clone();
        app.post(format!("/api/chat/conversations/{team}/participants"))
            .acting_as(me)
            .json(json!({ "participant_ids": [stranger.id] }))
            .await
            .assert_forbidden();

        // Reading or writing in their chats.
        for path in ["", "/messages", "/participants"] {
            app.get(format!("/api/chat/conversations/{team}{path}"))
                .acting_as(stranger)
                .await
                .assert_not_found();
        }
        app.post(format!("/api/chat/conversations/{team}/messages"))
            .acting_as(stranger)
            .json(json!({ "body": "hi" }))
            .await
            .assert_not_found();
    }

    // The two ends of one copy still can.
    app.post("/api/chat/conversations")
        .acting_as(me)
        .json(json!({ "participant_ids": [own[2].id], "direct": true }))
        .await
        .assert_successful();

    Ok(())
}

#[laravel::test(app = private)]
async fn the_people_and_emails_shown_are_of_ones_own_copy(app: Application) -> laravel::Result<()> {
    let (_, own) = people(&app).await?;
    let (_, others) = make_copy().await?;
    SentEmail::query().delete().await?;
    for (user, body) in [(&own[1], "for my Bob"), (&others[1], "for another Bob")] {
        laravel::model::create!(SentEmail {
            user_id: user.id,
            conversation_id: 1,
            subject: "New message",
            body: body,
        })
        .await?;
    }

    app.get("/mailbox")
        .acting_as(&own[0])
        .await
        .assert_see("for my Bob")
        .assert_dont_see("for another Bob")
        .assert_see("bob@example.com")
        .assert_dont_see("bob+");

    let page = app.get("/chat").acting_as(&own[0]).await;
    for user in &others {
        page.assert_dont_see(&format!("\"id\":\"{}\"", user.id));
    }

    Ok(())
}

#[laravel::test(app = private)]
async fn the_mobile_sign_in_cannot_enter_a_copy(app: Application) -> laravel::Result<()> {
    let (_, own) = people(&app).await?;
    let sign_in = |email: &str, password: &str| json!({ "email": email, "password": password, "device_name": "phone" });

    // The second is what is stored, which must not be a password's hash.
    assert_eq!(own[0].password.as_str(), "!");
    for password in ["password", "!"] {
        app.post("/api/mobile/devices")
            .json(sign_in(&own[0].email, password))
            .await
            .assert_status(422);
    }
    app.post("/api/mobile/devices")
        .json(sign_in("alice@example.com", "password"))
        .await
        .assert_successful();

    Ok(())
}

#[laravel::test(app = private)]
async fn past_the_limit_visitors_share_the_seeded_people(app: Application) -> laravel::Result<()> {
    app.seed(app::seeders::database).await;
    for _ in 0..3 {
        app.post("/copies/alice").await.assert_redirect_to("/chat");
    }

    let fourth = app.post("/copies/alice").await;
    fourth
        .assert_redirect_to("/chat")
        .assert_cookie_missing(DemoCopy::COOKIE);
    assert_eq!(DemoCopy::query().count().await?, 3);
    app.get("/chat")
        .with_cookies_from(&fourth)
        .await
        .assert_ok()
        .assert_see("sharing these chats");

    // Someone on another network still gets their own.
    app.post("/copies/alice")
        .with_ip([203, 0, 113, 7])
        .await
        .assert_redirect_to("/chat");
    assert_eq!(DemoCopy::query().count().await?, 4);

    Ok(())
}

fn public() -> Application {
    app::testing::configure().with_env("DEMO_PUBLIC", "true").create()
}

#[laravel::test(app = public)]
async fn a_public_demo_gives_copies_unless_told_otherwise(app: Application) -> laravel::Result<()> {
    app.seed(app::seeders::database).await;

    app.post("/copies/alice").await.assert_redirect_to("/chat");
    assert_eq!(DemoCopy::query().count().await?, 1);

    Ok(())
}

fn public_and_shared() -> Application {
    app::testing::configure()
        .with_env("DEMO_PUBLIC", "true")
        .with_env("DEMO_PRIVATE_COPIES", "false")
        .create()
}

#[laravel::test(app = public_and_shared)]
async fn a_public_demo_can_keep_the_chats_shared(app: Application) -> laravel::Result<()> {
    app.seed(app::seeders::database).await;

    app.post("/copies/alice").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_local_demo_shares_the_seeded_people(app: Application) -> laravel::Result<()> {
    app.seed(app::seeders::database).await;
    let alice = User::query().order_by(User::id).first_or_fail().await?;

    app.post("/copies/alice").await.assert_not_found();
    app.get("/chat").acting_as(&alice).await.assert_dont_see("/join/");
    app.post(format!("/login/{}", alice.id))
        .await
        .assert_redirect_to("/chat");

    Ok(())
}

static CLAUDE: LazyLock<MockHttpClient> = LazyLock::new(MockHttpClient::new);

fn private_with_claude() -> Application {
    CLAUDE.push_message_stream(BetaMessage::mock("From Claude."));
    CLAUDE.push_message_stream(BetaMessage::mock("From Claude."));

    app::testing::configure()
        .with_env("DEMO_PRIVATE_COPIES", "true")
        .with_env("DEMO_CLAUDE_PER_COPY", "1")
        .with_services(|app| {
            app.chat_bots()
                .add(Ada::with_claude(Claude::new(CLAUDE.client(), "claude-opus-5-5")));
        })
        .create()
}

#[laravel::test(app = private_with_claude)]
async fn each_copy_has_its_own_share_of_claude(app: Application) -> laravel::Result<()> {
    let (_, own) = make_copy().await?;
    let (_, others) = make_copy().await?;
    assert_eq!(CLAUDE.requests().len(), 0);

    // Alice spends her copy's one answer, so Bob's comes from the canned Ada.
    for (user, answer) in [
        (&own[0], "From Claude."),
        (&own[1], "(Your copy of the demo has used its answers from Claude"),
        (&others[0], "From Claude."),
    ] {
        let started = app
            .post("/api/chat/conversations")
            .acting_as(user)
            .json(json!({ "participant_ids": [{ "kind": "bot", "id": "1" }], "direct": true }))
            .await;
        let id = started.json()["id"].as_i64().unwrap();
        let messages = format!("/api/chat/conversations/{id}/messages");
        app.post(&messages)
            .acting_as(user)
            .json(json!({ "body": "hello" }))
            .await
            .assert_created();

        let answered = app.get(&messages).acting_as(user).await.json();
        let body = answered[0]["body"].as_str().unwrap();
        assert!(body.starts_with(answer), "{body}");
    }
    assert_eq!(CLAUDE.requests().len(), 2);

    Ok(())
}
