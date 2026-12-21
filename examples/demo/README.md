# musonza-chat demo

A small [Laravel for Rust](https://laravel.com/rust) app that shows off [`musonza-chat`](../../README.md): an inbox, group and direct conversations, live messages, typing indicators and who is online, reactions, read receipts, edit and unsend, and Ada, a bot whose replies stream in as she writes them.

![Bob watching Ada's reply stream in](screenshot.png)

It started from the Laravel for Rust skeleton (Inertia, React, TypeScript, Tailwind) and uses the crate from this repository, so it always runs against the current code.

## Run it

You need Rust 1.99 or newer and Node.js 22 or newer. Everything else (SQLite, the Reverb WebSocket server) comes with the app.

```shell
cd examples/demo
cp .env.example .env
npm install
cargo run -- key:generate
cargo run -- migrate
```

Start the WebSocket server and leave it running. Seeding sends messages, which are broadcast through it:

```shell
cargo run -- reverb:start
```

In a second terminal, also in `examples/demo`, seed the database, then start the app, its queue worker and Vite with `laravel dev` (or `npm run dev` without the Laravel CLI):

```shell
cargo run -- db:seed
npm run dev
```

Open http://localhost:8000, sign in as Alice, and open a private window as Bob. Everything either of you does shows up for the other straight away.

## Try this

- Start typing as Alice: Bob sees "Alice Moyo is typing…", and both see each other as here now in the header.
- Send a message, then react to it as Bob. Alice sees the reaction, and "Seen by Bob" under her message.
- Hover your own message to edit or unsend it. Unsent messages leave a placeholder for everyone.
- Write `@ada help` in Launch team, or use New, then "Chat with Ada". Her answer streams in word by word, then becomes an ordinary saved message.

## Where things are

| File | What it shows |
| --- | --- |
| `src/app.rs` | Registering `ChatServiceProvider`, the participant details hook, and Ada |
| `src/routes/web.rs` | Mounting the package's JSON routes behind the session login |
| `src/routes/channels.rs` | Authorizing the chat channels, including the presence channel |
| `src/chat/ada.rs` | A bot that streams its reply with `turn.stream()` |
| `src/chat/claude.rs` | Ada's answers from Claude, when `ANTHROPIC_API_KEY` is set |
| `src/chat/details.rs` | Names, initials and colors for users and the bot, in one query |
| `database/seeders/mod.rs` | Starting conversations and sending messages from code |
| `resources/js/components/ConversationPane.tsx` | Every live event: messages, edits, unsends, reactions, read receipts, presence, typing whispers and streamed bot replies |
| `resources/js/pages/Chat.tsx` | The inbox, kept current from each conversation's channel and the user's own channel |

Two settings in `.env.example` matter for a chat app:

- `BROADCAST_QUEUE_CONNECTION=sync` publishes broadcasts from the request that causes them, so live updates never wait behind a bot's reply on the queue.
- The queue worker runs with `--concurrency 4`, so several bots can answer at once.

## Ada with a real model

Out of the box Ada gives canned answers, so the demo needs no API key. To have her answer with Claude, add a key from the [Claude Console](https://platform.claude.com) to `.env` and restart the app and its queue worker:

```shell
ANTHROPIC_API_KEY=sk-ant-...
# Optional: another model. Defaults to claude-opus-5-5.
ADA_MODEL=claude-opus-5-5
```

She then sends Claude the conversation's recent history (each group message with its sender's name), streams the answer into the chat as it arrives, and saves it as an ordinary message. If the call fails, she says so in the chat and the error goes to the log. `src/chat/claude.rs` has the whole integration, using Anthropic's [Rust SDK](https://crates.io/crates/anthropic). Laravel for Rust has no AI SDK of its own yet, so any other provider's client works the same way: push its text to the `ReplyStream` and return the finished message.

The sign-in page lets anyone be anyone, which is fine for a demo and nothing else. A real app would use the starter kit's login.
