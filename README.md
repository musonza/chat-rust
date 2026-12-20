# musonza-chat for Laravel for Rust

Conversations, participants and messages for [Laravel for Rust](https://laravel.com/rust) apps. A Rust take on [musonza/chat](https://github.com/musonza/chat), not a line-by-line port.

> Status: early. Built against `laravel-rust` 0.4 (beta), whose APIs may still change.

## Install

```shell
cargo add musonza-chat
```

```rust
// src/app.rs
Application::configure()
    .with_providers(|providers| {
        providers.add(musonza_chat::ChatServiceProvider);
    })
```

Then `laravel migrate` creates `chat_conversations`, `chat_participants` and `chat_messages`.

Make your user model a participant:

```rust
use musonza_chat::{Messageable, ParticipantRef};

impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id)
    }
}
```

## Use

```rust
use musonza_chat::{Conversation, InboxOptions, MessagePage, NewConversation, OutgoingMessage, inbox};

// Group and direct conversations
let mut team = NewConversation::group([&alice, &bob, &carol]).name("Team").start().await?;
let mut dm = Conversation::find_or_start_direct(&alice, &bob).await?;

// Messages
dm.send(&alice, "Hello").await?;
team.send(&bob, OutgoingMessage::text("photo.jpg").kind("image").data(json!({ "url": url }))).await?;

// Reading
let page = dm.messages_for(&bob, MessagePage::latest(25)).await?;        // newest first
let older = dm.messages_for(&bob, MessagePage::before(page[24].id, 25)).await?;
let unread = dm.unread_count(&bob).await?;
dm.mark_read(&bob).await?;

// Members, history, archive
team.add_participants(&[dave.participant_ref()]).await?;
team.remove_participants(&[carol.participant_ref()]).await?;
dm.clear(&bob).await?;      // hides history for Bob only
dm.archive(&bob).await?;

// Inbox: most recent activity first, with unread counts, in three queries
let entries = inbox(&bob, InboxOptions::default()).await?;
```

Errors are a `ChatError` enum with HTTP statuses attached (403 for non-members, 409 for a duplicate direct conversation, 422 for invalid input), so handlers can return them with `?`.

Events, dispatched after each change commits: `ConversationStarted`, `ParticipantsJoined`, `ParticipantsLeft`, `MessageSent`.

## What changed from the PHP package

| | PHP package | This crate |
| --- | --- | --- |
| Read state | One `chat_message_notification` row per recipient per message | A read position (`last_read_message_id`) per participant. Sending to a 500-person group writes 1 row, not 501 |
| Unread counts | Count notification rows | Count messages after the read position; the whole inbox in one grouped query |
| One DM per pair | Look up both users' conversations and intersect them, then insert (racy) | A unique `direct_key` column; the database refuses a duplicate even under concurrent requests |
| Clearing a conversation | Soft-delete every notification row for that user | One `cleared_through_message_id` value |
| Message author | Via the participation row, lost when someone leaves | `sender_type`/`sender_id` stored on the message |
| Paging | Offset pagination | Cursor paging by message id, stable as new messages arrive |
| Participants | Eloquent morph relation | `ParticipantRef` value plus a `Messageable` trait |
| New members | Could see the whole backlog as unread | Start with existing messages marked read |
| Errors | Generic exceptions | Typed `ChatError` with HTTP statuses |

## Not ported yet

Reactions, per-message delete and flagging for one user, encrypted bodies, HTTP routes, broadcasting over Reverb, and a participant details hook. Each fits the new schema as an addition.

## Tests

```shell
cargo test
```

Tests run against SQLite with `refresh_database`, each in its own transaction.

Note for 0.4: the `database` feature of `laravel-rust` does not compile on its own without a driver feature, so build this crate through `cargo test` or an application that picks a driver.
