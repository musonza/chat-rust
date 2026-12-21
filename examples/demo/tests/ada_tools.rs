use std::sync::LazyLock;

use anthropic::transport::mock::MockHttpClient;
use anthropic::types::beta::messages::{BetaMessage, BetaToolUseBlockParam};
use app::chat::{Ada, Claude};
use app::models::User;
use laravel::testing::prelude::*;
use musonza_chat::{Conversation, MessagePage, ParticipantRef, RegistersBots};

async fn seeded(app: &Application) -> laravel::Result<Vec<User>> {
    app.seed(app::seeders::database).await;
    User::query().order_by(User::id).get().await
}

async fn team(app: &Application, user: &User) -> Conversation {
    let inbox = app.get("/api/chat/conversations").acting_as(user).await.json();
    let id = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["conversation"]["name"] == "Launch team")
        .expect("the Launch team group")["conversation"]["id"]
        .as_i64()
        .unwrap();
    Conversation::find_or_fail(id).await.unwrap()
}

/// Asks Ada in Launch team as `user`, and returns her answer.
async fn ask(app: &Application, user: &User, body: &str) -> laravel::Result<String> {
    let team = team(app, user).await;
    app.post(format!("/api/chat/conversations/{}/messages", team.id))
        .acting_as(user)
        .json(json!({ "body": body }))
        .await
        .assert_created();

    let page = team.messages_for(user, MessagePage::latest(1)).await?;
    assert_eq!(page[0].sender(), ParticipantRef::new("bot", 1));
    Ok(page[0].body.clone())
}

#[laravel::test]
async fn canned_ada_searches_the_conversation(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;

    let answer = ask(&app, &users[1], "@ada find checklist").await?;

    assert!(
        answer.starts_with("Messages mentioning “checklist”: 1 message from Carol Dube"),
        "{answer}"
    );
    assert!(answer.contains("launch checklist"), "{answer}");

    Ok(())
}

#[laravel::test]
async fn canned_ada_catches_you_up(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;

    // Alice last wrote the pinned first message; everything after is news.
    let answer = ask(&app, &users[0], "@ada what did I miss?").await?;

    assert!(answer.starts_with("Since you last wrote: "), "{answer}");
    assert!(answer.contains("Bob Ncube (2)"), "{answer}");
    assert!(answer.contains("Carol Dube (2)"), "{answer}");

    Ok(())
}

#[laravel::test]
async fn canned_ada_lists_the_pins(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;

    let answer = ask(&app, &users[2], "@ada what's pinned?").await?;

    assert!(
        answer.contains("Alice Moyo: \"Morning all! The chat demo is live.\""),
        "{answer}"
    );

    Ok(())
}

static CLAUDE_WITH_TOOLS: LazyLock<MockHttpClient> = LazyLock::new(MockHttpClient::new);

fn claude_with_tools() -> Application {
    // The seeder's `@ada what can you do?` gets an answer first.
    CLAUDE_WITH_TOOLS.push_message_stream(BetaMessage::mock("I answer questions."));

    app::testing::configure()
        .with_services(|app| {
            app.chat_bots().add(Ada::with_claude(Claude::new(
                CLAUDE_WITH_TOOLS.client(),
                "claude-opus-5-5",
            )));
        })
        .create()
}

#[laravel::test(app = claude_with_tools)]
async fn claude_searches_with_adas_tools(app: Application) -> laravel::Result<()> {
    let users = seeded(&app).await?;
    let search = BetaToolUseBlockParam::builder()
        .id("toolu_1")
        .name("search_conversation")
        .input(json!({ "query": "checklist" }))
        .build();
    CLAUDE_WITH_TOOLS
        .push_message_stream(BetaMessage::mock([search]))
        .push_message_stream(BetaMessage::mock("Carol asked Alice for the launch checklist."));

    let answer = ask(&app, &users[1], "@ada who asked about the checklist?").await?;
    assert_eq!(answer, "Carol asked Alice for the launch checklist.");

    let requests = CLAUDE_WITH_TOOLS.requests();
    let first = requests[requests.len() - 2].json();
    let names: Vec<_> = first["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["search_conversation", "catch_up", "pinned_messages"]);

    let second = requests.last().unwrap().json();
    let messages = second["messages"].as_array().unwrap();
    let result = &messages.last().unwrap()["content"][0];
    assert_eq!(result["type"], "tool_result");
    assert_eq!(result["tool_use_id"], "toolu_1");
    let text = result["content"].to_string();
    assert!(text.contains("Carol Dube at"), "{text}");
    assert!(text.contains("can you share the launch checklist?"), "{text}");

    Ok(())
}

static LIMITED_CLAUDE: LazyLock<MockHttpClient> = LazyLock::new(MockHttpClient::new);

fn limited_claude() -> Application {
    LIMITED_CLAUDE.push_message_stream(BetaMessage::mock("I answer questions."));

    app::testing::configure()
        .with_services(|app| {
            let claude = Claude::new(LIMITED_CLAUDE.client(), "claude-opus-5-5");
            app.chat_bots().add(Ada::with_claude(claude).hourly_limit(1));
        })
        .create()
}

#[laravel::test(app = limited_claude)]
async fn ada_goes_canned_past_the_hourly_limit(app: Application) -> laravel::Result<()> {
    // The seeder's question to Ada spends the hour's one Claude answer.
    let users = seeded(&app).await?;
    let before = LIMITED_CLAUDE.requests().len();

    let answer = ask(&app, &users[2], "@ada what's pinned?").await?;

    assert!(answer.starts_with("(I've hit this demo's hourly limit"), "{answer}");
    assert!(answer.contains("Morning all!"), "{answer}");
    assert_eq!(LIMITED_CLAUDE.requests().len(), before);

    Ok(())
}
