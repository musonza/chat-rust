# Bots

A bot is a participant whose replies come from code: a help desk, a command runner, or an AI model. The PHP package let any model (such as a `Bot`) take part in conversations, but answering was left to the app. Here you implement `Bot`, register it, and the package delivers each message meant for the bot and sends its reply.

```rust
use musonza_chat::{Bot, BotTurn, OutgoingMessage, ParticipantRef, RegistersBots};

struct Assistant { /* your model client */ }

impl Bot for Assistant {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", 1)   // no table or model needed
    }

    fn handle(&self) -> Option<&str> {
        Some("assistant")               // answers "@assistant" in groups
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        // turn.transcript(): recent messages, oldest first, each marked from_bot
        // or not, which maps straight onto a chat model's assistant/user turns.
        let answer = self.complete(turn.transcript()).await?;
        Ok(Some(answer.into()))         // None sends nothing
    }
}

// src/app.rs
.with_services(|app| {
    app.chat_bots().add(Assistant::new());
})

// Put the bot in conversations like anyone else
let dm = Conversation::find_or_start_direct(&alice, &ParticipantRef::new("bot", 1)).await?;
team.add_participants(&[ParticipantRef::new("bot", 1)]).await?;
```

How it behaves:

- By default a bot answers every message in a direct conversation, and in groups only messages that mention its handle (`@assistant,` counts, `@assistants` does not). Override `should_reply` for commands, keywords or anything else; it runs while the message is sent, so keep it cheap.
- Replies run in a queued job (`ReplyAsBot`, 3 tries), so a slow model never holds up the request that sent the message. On the `sync` queue connection the reply is sent before `send` returns; with a real queue, run a worker.
- `turn.history` holds up to `history_limit()` earlier messages (20 by default), as the bot can see them.
- A message from a registered bot never wakes a bot, so two bots can't reply to each other forever. A bot that is removed or unregistered before its job runs sends nothing.
- A bot can do more than reply: `turn.conversation` is there to react, send several messages, or return `None` and act elsewhere.

## Streaming replies

A bot backed by a language model can show its answer while it is being written, the way chat assistants do. Call `turn.stream()`, push text as it arrives, and return the finished stream:

```rust
async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
    let mut stream = turn.stream().await;          // members see "Assistant is typing"
    stream.status("Reading the docs…").await;      // optional progress line

    let mut tokens = self.model.stream(turn.transcript()).await?;
    while let Some(token) = tokens.next().await {
        stream.push(token?).await;                 // batched to at most one delta per 100 ms
    }

    Ok(Some(stream.finish().await))                // saved as one ordinary message
}
```

The stream goes out on the conversation's channel, straight to the broadcast connection rather than through the queue, and nothing is written to the database until the reply is saved:

| Event | Payload | Client does |
| --- | --- | --- |
| `BotReplyStarted` | `conversation_id`, `stream_id`, `bot`, `reply_to` | Show an empty bubble or a typing indicator for `bot` |
| `BotReplyStatus` | `stream_id`, `bot`, `status` | Show the status line in the bubble |
| `BotReplyDelta` | `stream_id`, `bot`, `seq`, `delta` | Append `delta` to the bubble, in `seq` order |
| `BotReplyEnded` | `stream_id`, `bot`, `message` | Replace the bubble with `message` (the saved reply), or drop it when `message` is `null` |

`BotReplyEnded` always follows a started stream, also when the bot returns `None` or fails. A retried job streams under a new `stream_id`, so a client never appends a retry to a failed attempt. `MessageSent` for the saved reply goes out as usual too; de-duplicate by message id. The stream reaches every member's page, so it carries no more than the saved message will.

For complete bots, see the recipes: [a Claude assistant that streams its replies](../recipes/claude-assistant.md) and [a slash-command bot](../recipes/command-bot.md).
