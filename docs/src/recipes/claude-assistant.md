# A Claude assistant that streams its replies

**Goal:** an AI assistant people can DM, or mention as `@assistant` in a group, whose answer appears word by word as Claude writes it and is then saved as an ordinary message.

**Uses:** the `Bot` trait, `turn.stream()`, and Anthropic's [Rust SDK](https://crates.io/crates/anthropic).

The demo's Ada is a fuller version of this bot, with tools that search the conversation and an hourly budget: see [`examples/demo/src/chat`](https://github.com/musonza/chat-rust/tree/main/examples/demo/src/chat).

## 1. Dependencies and settings

```toml
# Cargo.toml
anthropic = { version = "0.3", default-features = false, features = ["rustls"] }
```

```rust
// src/config/services.rs
use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Anthropic {
    #[env("ANTHROPIC_API_KEY")]
    pub api_key: Option<String>,
    #[env("ASSISTANT_MODEL", default = "claude-opus-5-5")]
    pub model: String,
}
```

```shell
# .env
ANTHROPIC_API_KEY=sk-ant-...
```

## 2. The bot

```rust
// src/chat/assistant.rs
use anthropic::Client;
use anthropic::types::beta::messages::{BetaMessageParam, MessageCreateParams};
use musonza_chat::{Bot, BotTurn, OutgoingMessage, ParticipantRef, participant_details};

const SYSTEM: &str = "You are a helpful assistant in a team chat. Answer in a few sentences \
of plain text. In group conversations each message starts with the sender's name.";

pub fn assistant() -> ParticipantRef {
    ParticipantRef::new("bot", 1) // no table or model needed
}

pub struct Assistant {
    client: Client,
    model: String,
}

impl Assistant {
    pub fn new(api_key: &str, model: impl Into<String>) -> laravel::Result<Self> {
        let client = Client::new(api_key.to_owned()).map_err(failed)?;
        Ok(Self { client, model: model.into() })
    }
}

impl Bot for Assistant {
    fn participant(&self) -> ParticipantRef {
        assistant()
    }

    fn handle(&self) -> Option<&str> {
        Some("assistant") // answers "@assistant" in groups, everything in DMs
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        // Members see the assistant typing straight away.
        let mut stream = turn.stream().await;

        let params = MessageCreateParams::new(self.model.as_str(), transcript(&turn).await?, 4096)
            .system(SYSTEM);
        let mut events = self
            .client
            .beta()
            .messages()
            .create_stream(params)
            .accumulate()
            .await
            .map_err(failed)?;

        while let Some(event) = events.try_next().await.map_err(failed)? {
            if let Some(text) = event.text_delta() {
                stream.push(text).await; // batched to at most one broadcast per 100 ms
            }
        }

        if stream.text().trim().is_empty() {
            return Ok(None); // nothing to save; the stream still ends for everyone
        }
        // The package saves this as one ordinary message, then ends the stream.
        Ok(Some(stream.finish().await))
    }
}

/// The recent conversation as Claude turns: the bot's lines as the
/// assistant's, everyone else's as the user's (with names in groups).
/// Lines in a row from the same side are joined, and it starts with a user turn.
async fn transcript(turn: &BotTurn) -> laravel::Result<Vec<BetaMessageParam>> {
    let lines = turn.transcript();
    let names = participant_details(lines.iter().map(|line| line.sender.clone())).await?;
    let group = !turn.conversation.is_direct();

    let mut turns: Vec<(bool, String)> = Vec::new();
    for line in lines.iter().skip_while(|line| line.from_bot) {
        let text = if group && !line.from_bot {
            let name = names.get(&line.sender).and_then(|d| d["name"].as_str()).unwrap_or("Someone");
            format!("{name}: {}", line.body)
        } else {
            line.body.clone()
        };
        match turns.last_mut() {
            Some((from_bot, joined)) if *from_bot == line.from_bot => {
                joined.push_str("\n\n");
                joined.push_str(&text);
            }
            _ => turns.push((line.from_bot, text)),
        }
    }

    Ok(turns
        .into_iter()
        .map(|(from_bot, text)| if from_bot { BetaMessageParam::assistant(text) } else { BetaMessageParam::user(text) })
        .collect())
}

fn failed(error: impl std::fmt::Display) -> laravel::Error {
    laravel::abort_with(502, format!("Claude request failed: {error}"))
}
```

`turn.transcript()` holds the new message and up to 20 earlier ones (`history_limit()`), oldest first, as the bot can see them, with unsent messages left out.

## 3. Register it

```rust
// src/app.rs
use musonza_chat::RegistersBots;

.with_services(|app| {
    let settings = app.config().get::<Anthropic>().cloned();
    if let Some(Anthropic { api_key: Some(key), model }) = settings {
        match Assistant::new(&key, model) {
            Ok(bot) => { app.chat_bots().add(bot); }
            Err(error) => laravel::report(error),
        }
    }
})
```

Replies run in a queued job, so run a queue worker (`laravel queue:work`), or use the `sync` queue while developing. Set `BROADCAST_QUEUE_CONNECTION=sync` so the streamed text isn't stuck behind other jobs.

## 4. Let people talk to it

The bot is a participant like any other. Add it to a group:

```rust
team.add_participants(&[assistant()]).await?;
```

or give users a route that opens a DM with it (the package's own `POST /conversations` only starts conversations between users):

```rust
pub async fn talk_to_assistant(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<serde_json::Value>> {
    let conversation = Conversation::find_or_start_direct(&user, &assistant()).await?;
    Ok(Json(json!({ "id": conversation.id })))
}
```

## 5. Show the stream

In the browser, the reply arrives on the conversation's channel as `BotReplyStarted`, then `BotReplyDelta` events, then `BotReplyEnded` with the saved message:

```tsx
type Stream = { id: string; text: string; status: string | null };
const [streams, setStreams] = useState<Record<string, Stream>>({});

const channel = `chat.conversations.${id}`;
useEcho(channel, 'BotReplyStarted', (e: { stream_id: string }) =>
    setStreams((s) => ({ ...s, [e.stream_id]: { id: e.stream_id, text: '', status: null } })),
);
useEcho(channel, 'BotReplyStatus', (e: { stream_id: string; status: string }) =>
    setStreams((s) => (s[e.stream_id] ? { ...s, [e.stream_id]: { ...s[e.stream_id], status: e.status } } : s)),
);
useEcho(channel, 'BotReplyDelta', (e: { stream_id: string; delta: string }) =>
    setStreams((s) =>
        s[e.stream_id] ? { ...s, [e.stream_id]: { ...s[e.stream_id], text: s[e.stream_id].text + e.delta, status: null } } : s,
    ),
);
useEcho(channel, 'BotReplyEnded', (e: { stream_id: string; message: Message | null }) => {
    setStreams(({ [e.stream_id]: _, ...rest }) => rest);
    if (e.message) addMessage(e.message); // de-duplicate by id: MessageSent brings it too
});
```

Render each entry of `streams` as a bubble after the saved messages, with a blinking cursor while it grows.

## Going further

- **Progress lines:** `stream.status("Looking that up…").await` shows a line in the bubble, for example while a tool runs.
- **Tools:** let Claude search the conversation as the person who asked, with `musonza_chat::search_messages`. The demo's [`claude.rs`](https://github.com/musonza/chat-rust/blob/main/examples/demo/src/chat/claude.rs) has the tool-use loop.
- **Cost control:** answer only when `should_reply` says so, keep `history_limit()` small, and cap answers per hour on a public site, as the demo's `ADA_HOURLY_LIMIT` does.
- **Failures:** an error from `reply` fails the job and the queue retries it, streaming under a new `stream_id`. To say sorry in the chat instead, catch the error, `laravel::report` it, and return a message.
