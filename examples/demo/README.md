# musonza-chat demo

A small [Laravel for Rust](https://laravel.com/rust) app that shows off [`musonza-chat`](../../README.md): an inbox, group and direct conversations, live messages, typing indicators and who is online, reactions, read receipts, edit and unsend, file and image attachments, threaded replies, search, @mentions, pinned messages and conversations, muting and unread emails, group admin, and Ada, a bot whose replies stream in as she writes them.

> **Demo only.** Anyone can sign in as anyone, without a password. Don't copy the sign-in (`src/http/handlers/sessions.rs` and its routes) into a real app; use the starter kit's login. Outside `APP_ENV=local` the demo won't start unless `DEMO_PUBLIC=true`; read [DEPLOY.md](DEPLOY.md) before hosting it.

![Bob watching Ada's reply stream in](screenshot.png)

It is a web app, but the API behind it isn't only for the web: [`examples/mobile`](../mobile) is a small Flutter app for the same server, and [Use it from a mobile app](../../docs/src/getting-started/mobile-apps.md) explains how.

It started from the Laravel for Rust skeleton (Inertia, React, TypeScript, Tailwind) and uses the crate from this repository, so it always runs against the current code.

## Run it

You need Rust 1.99 or newer and Node.js 22.18+, 24.11+ or 26+ (not 23 or 25). Everything else (SQLite, the Reverb WebSocket server) comes with the app.

The demo uses ports 8000 (the app), 8080 (Reverb) and 5173 (Vite). If something won't start because its port is in use, look for a demo you started earlier and stop it first.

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

- **Typing and online status:** start typing as Alice. Bob sees "typing…" in the conversation's header and in his inbox, even with another conversation open. Green dots show who is online; close Bob's window and Alice sees "Last seen just now" under his name.
- **Notes to self:** use New, then "Notes to self", for a conversation only you are in.
- Send a message, then react to it as Bob. Alice sees the reaction, and "Seen by Bob" under her message.
- Hover your own message to edit or unsend it. On a phone or tablet, tap the ⋯ beside any message for everything these steps say to hover for. Unsent messages leave a placeholder for everyone.
- **Attachments:** drag images or files onto a conversation (or paste them, or use 📎). Images show as previews, other files as downloads, for everyone at once.
- **Replies:** hover a message and choose Reply, or click "2 replies" in Launch team. The thread opens beside the conversation, and replies quote their message in the main timeline.
- **Search:** type in "Search all messages". Results come from every conversation you're in; click one to jump to it, highlighted.
- **Mentions:** type `@` in a group to pick someone. They get an `@` badge on the conversation and the message in their Mentions tab, live.
- **Pins:** hover a message and choose Pin: it's pinned for everyone and shows in the bar under the header. "Pin chat" keeps a conversation at the top of your own inbox.
- **Save to notes:** hover a message and choose Save. A copy goes to your notes to self, labelled with who wrote it; click the label to go back to the original.
- **Muting and unread emails:** sign out of Bob's window (or close it), then message him as Alice. A minute later the email he would get lands in the mailbox (✉️ beside New). Mute a conversation with 🔔 and only @mentions email you.
- **Group admin:** open ⚙ in Launch team as Alice, its admin. Rename it, add or remove people, make Bob an admin; everyone sees the change live. As Carol, a member, the controls are gone and the server refuses the same requests.
- Write `@ada help` in Launch team, or use New, then "Chat with Ada". Her answer streams in word by word, then becomes an ordinary saved message.
- **Add Ada to a group:** use New and pick her along with someone else, or, as a group's admin, add or remove her in ⚙. Then write `@ada hello`. Like any new member, she starts with no earlier messages. She is a participant of another kind (`bot`, not `user`), which users can add because `src/app.rs` allows it with `addable("bot", by_anyone())`.
- **Ada's tools:** as Alice in Launch team, ask `@ada what did I miss?`, `@ada find checklist` or `@ada what's pinned?`. She looks it up as you, so she never shows you a message you couldn't see yourself.

## Where things are

| File | What it shows |
| --- | --- |
| `src/app.rs` | Registering `ChatServiceProvider`, the participant details hook, and Ada, whom anyone may add to a conversation |
| `src/routes/web.rs` | Mounting the package's JSON routes behind the session login |
| `src/routes/channels.rs` | Authorizing the chat channels, including the presence channel |
| `src/routes/api.rs`, `src/http/guards.rs`, `src/http/handlers/devices.rs` | The same routes and channels for the mobile app, behind a token |
| `src/chat/push.rs` | Push notifications through Firebase, off until it is set up |
| `src/chat/ada.rs` | A bot that streams its reply with `turn.stream()` |
| `src/chat/claude.rs` | Ada's answers from Claude, when `ANTHROPIC_API_KEY` is set, with a tool-use loop |
| `src/chat/tools.rs` | Ada's tools: search the conversation, catch the asker up, list pinned messages |
| `src/chat/details.rs` | Names, initials and colors for users and the bot, in one query |
| `src/chat/notify.rs` | The unread notifier: files each email in the demo's mailbox instead of sending it |
| `src/http/handlers/mailbox.rs` | The mailbox page |
| `database/seeders/mod.rs` | Starting conversations and sending messages from code |
| `src/chat/sample.rs`, `src/http/handlers/copies.rs` | A private copy of the sample chats for each visitor of a public demo, and an `addable` rule (in `src/chat/details.rs`) that keeps the copies apart |
| `resources/js/components/ConversationPane.tsx` | Every live event: messages, edits, unsends, reactions, pins, renames, read receipts, who has it open (the presence channel), typing (sent with `POST /typing`) and streamed bot replies; jumping to a message; mute and pin |
| `resources/js/components/Composer.tsx` | Sending text and files (`multipart/form-data`), drag and drop, and @-mention autocomplete |
| `resources/js/components/ThreadPanel.tsx`, `PinsPanel.tsx`, `GroupSettings.tsx` | The side panels: a thread, pinned messages, and group admin |
| `resources/js/pages/Chat.tsx` | The inbox, search and the mentions feed, kept current from each conversation's channel and the user's own channel |
| `resources/js/lib/presence.ts` | Heartbeats while the page is open, going offline on close, and following `PresenceChanged` and `ParticipantTyping` for every conversation |

A few settings in `.env.example` matter for a chat app:

- The queue worker runs with `--concurrency 4`, so several bots can answer at once. Unread emails are delayed jobs on the same queue.
- `CHAT_NOTIFY_AFTER_MINUTES=1` sends unread emails after a minute instead of ten, and `CHAT_CONVERSATION_URL` puts a link back to the conversation in them.
- `CHAT_MEMBER_REMOVAL=admins` lets only group admins add and remove people.

## Ada with a real model

Out of the box Ada gives canned answers, so the demo needs no API key. To have her answer with Claude, add a key from the [Claude Console](https://platform.claude.com) to `.env` and restart the app and its queue worker:

```shell
ANTHROPIC_API_KEY=sk-ant-...
# Optional: another model. Defaults to claude-opus-5-5.
ADA_MODEL=claude-opus-5-5
```

She then sends Claude the conversation's recent history (each group message with its sender's name), streams the answer into the chat as it arrives, and saves it as an ordinary message. Claude also gets three tools: `search_conversation`, `catch_up` (what others wrote since the asker last wrote) and `pinned_messages`. While one runs, the chat shows what Ada is doing ("Searching for “checklist”…"), and the results go back to Claude for the answer. Each tool reads as the person who asked, through the package's own `search_messages`, `messages_for` and `pinned_messages`, so it respects when they joined, what they cleared and what they deleted.

Without a key, the canned Ada uses the same tools for "find …", "what did I miss?" and "what's pinned?", and answers with a plain list instead of a summary. If the call fails, she says so in the chat and the error goes to the log. `src/chat/claude.rs` has the whole integration, using Anthropic's [Rust SDK](https://crates.io/crates/anthropic). Any other provider's client works the same way, and so does the AI SDK that Laravel for Rust has since 0.5 (its `ai` feature): push the text to the `ReplyStream` and return the finished message.

## Host it

[DEPLOY.md](DEPLOY.md) has the steps for Laravel Cloud and for any other host, and what to set before opening the demo to the public: `DEMO_PUBLIC` swaps uploads for placeholders, masks profanity and rate-limits sending and typing, `DEMO_PRIVATE_COPIES` gives each visitor their own copy of the sample chats, `DEMO_RESET_DAILY` reseeds the data every day, and `ADA_HOURLY_LIMIT` caps Claude answers per hour so strangers can't run up the bill.

The settings in `.env.example` are for your own machine: debug mode is on and the Reverb secret is public. DEPLOY.md has the ones to host with.
