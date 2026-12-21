# A slash-command bot

**Goal:** a bot that answers commands such as `/roll 2d6`, `/time` and `/help` in any conversation it's in, and stays quiet otherwise. No AI model, no streaming.

**Uses:** the `Bot` trait with a custom `should_reply`.

## The bot

```rust
// src/chat/commands.rs
use musonza_chat::{Bot, BotTurn, Incoming, OutgoingMessage, ParticipantRef};
use serde_json::json;

pub fn commands_bot() -> ParticipantRef {
    ParticipantRef::new("bot", 2)
}

pub struct Commands;

impl Bot for Commands {
    fn participant(&self) -> ParticipantRef {
        commands_bot()
    }

    /// Runs while the message is being sent, so keep it cheap: no queries.
    fn should_reply(&self, incoming: &Incoming) -> bool {
        incoming.message.body.trim_start().starts_with('/')
    }

    /// Commands don't need earlier messages.
    fn history_limit(&self) -> u64 {
        0
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        let body = turn.message.body.trim();
        let (command, args) = body.split_once(' ').unwrap_or((body, ""));

        let answer = match command {
            "/help" => "Commands: /roll NdM, /time, /help".to_string(),
            "/time" => format!("It's {} here.", laravel::now().strftime("%H:%M")),
            "/roll" => match roll(args.trim()) {
                Some((rolls, total)) => format!("🎲 {rolls:?} = {total}"),
                None => "Try /roll 2d6".to_string(),
            },
            _ => return Ok(None), // not ours: say nothing
        };

        // A reply to the command, marked as a bot message your UI can style.
        Ok(Some(
            OutgoingMessage::text(answer)
                .reply_to(turn.message.id)
                .kind("command")
                .data(json!({ "command": command })),
        ))
    }
}

fn roll(spec: &str) -> Option<(Vec<u32>, u32)> {
    let (count, sides) = spec.split_once('d')?;
    let count: u32 = if count.is_empty() { 1 } else { count.parse().ok()? };
    let sides: u32 = sides.parse().ok()?;
    if !(1..=20).contains(&count) || !(2..=1000).contains(&sides) {
        return None;
    }
    let rolls: Vec<u32> = (0..count).map(|_| rand::random_range(1..=sides)).collect();
    let total = rolls.iter().sum();
    Some((rolls, total))
}
```

(`rand` 0.9 or newer for `random_range`; use any source of randomness you like.)

## Register it and add it to conversations

```rust
// src/app.rs
use musonza_chat::RegistersBots;

.with_services(|app| {
    app.chat_bots().add(Commands);
})
```

```rust
// When a group is created, say
team.add_participants(&[commands_bot()]).await?;
```

## How it behaves

- `should_reply` replaces the default rule (every DM message, and group messages that mention the bot's handle), so this bot answers commands in groups without being mentioned.
- Replies come from a queued job, so the sender gets their response at once and the answer follows; with the `sync` queue it arrives before `send` returns.
- Messages from registered bots never wake bots, so a bot that answers `/help` with text starting with `/` can't loop.
- Several bots can sit in one conversation. Each decides for itself; give them distinct `ParticipantRef`s.
- `turn.conversation` is a full `Conversation`, so a command can do more than reply: `/pin` could call `message.pin(...)`, `/rename` could call `update_details_as(&turn.message.sender(), ...)` to act with the sender's permissions.
