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

Then `laravel migrate` creates `chat_conversations`, `chat_participants`, `chat_messages` and `chat_reactions`.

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

// Reactions: one of each per person per message
message.react(&bob, "👍").await?;
message.toggle_reaction(&bob, "🎉").await?;
let summary = message.reaction_summary(&bob).await?;        // [{ reaction, count, reacted }]
let by_message = Message::reaction_summaries(&ids, &bob).await?; // a whole page in one query
```

## Removing members

By default members can only leave a group; nobody can remove someone else. Set `CHAT_MEMBER_REMOVAL` to change that:

| Value | Who can remove another member |
| --- | --- |
| `leave_only` (default) | Nobody |
| `admins` | Admins of the conversation. Whoever starts a group (`NewConversation::created_by`, or the user who calls `POST /conversations`) is its first admin, and admins can promote others |
| `any_member` | Any member, as in the PHP package |

An unknown value stops the app from booting. In code, `conversation.remove_participant_as(&actor, &target, rule)` applies the rule, while `remove_participants` is unchecked for the app's own trusted code.

## HTTP routes

A JSON API that acts as the logged-in user. Mount it with your own prefix and authentication:

```rust
.with_routing(|routing, _| {
    routing.api(|route| {
        route.prefix("/chat").middleware(Authenticate::via::<ApiTokens>()).group(|route| {
            musonza_chat::http::routes::<User>(route);
        });
    });
})
```

| Method | Path | Does |
| --- | --- | --- |
| GET | `/conversations?archived=&limit=` | Inbox with unread counts |
| POST | `/conversations` | Start a group (`participant_ids`, `name`, `public`, `data`) or a direct conversation (`direct: true`, one id; an existing one comes back with 200) |
| GET | `/conversations/{id}` | Conversation, participants, unread count |
| PATCH | `/conversations/{id}` | Rename or replace data |
| POST | `/conversations/{id}/participants` | Add members (`participant_ids`) |
| DELETE | `/conversations/{id}/participants/{user_id}` | Leave, or remove a member if the removal rule allows |
| PUT | `/conversations/{id}/participants/{user_id}/role` | Admins set `role` to `admin` or `member` |
| GET | `/conversations/{id}/messages?before=&limit=` | Messages newest first, each with reactions |
| POST | `/conversations/{id}/messages` | Send (`body`, `type`, `data`) |
| POST | `/conversations/{id}/read` | Mark read |
| POST | `/conversations/{id}/clear` | Clear history for me |
| POST / DELETE | `/conversations/{id}/archive` | Archive / unarchive for me |
| POST | `/conversations/{id}/messages/{message}/reactions` | React (`reaction`) |
| DELETE | `/conversations/{id}/messages/{message}/reactions/{reaction}` | Remove my reaction |

Every route needs a logged-in user, and conversation routes need that user to be a member: anyone else gets a 404, so conversation ids can't be probed. Unlike the PHP routes, clients never say who they are in the request body; the sender is always the logged-in user.

Errors are a `ChatError` enum with HTTP statuses attached (403 for non-members, 409 for a duplicate direct conversation, 422 for invalid input), so handlers can return them with `?`.

Events, dispatched after each change commits: `ConversationStarted`, `ParticipantsJoined`, `ParticipantsLeft`, `MessageSent`, `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`.

## Live updates

Every event except `ConversationStarted` also broadcasts over the app's broadcast connection ([Reverb](https://reverb.laravel.com)), on private channels:

| Channel | Who may subscribe | Events |
| --- | --- | --- |
| `chat.conversations.{id}` | Members of the conversation | `MessageSent` (with the whole message), `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`, `ParticipantsJoined`, `ParticipantsLeft` |
| `chat.participants.{kind}.{id}`, such as `chat.participants.user.42` | That participant only | `ParticipantsJoined` and `ParticipantsLeft` for conversations they were added to or removed from, so an inbox can pick up a new conversation |

Register the authorization handlers with the app's channels, using the same user type as the routes:

```rust
.with_routing(|routing, _| {
    routing.channels(|channel| {
        musonza_chat::broadcasting::channels::<User>(channel);
    });
})
```

Then set `BROADCAST_CONNECTION=reverb` and the `REVERB_*` variables as in the [broadcasting guide](https://github.com/laravel/rust-framework/blob/0.x/docs/broadcasting.md). Until then broadcasts go to `discard`, the framework's default. Set `CHAT_BROADCAST=false` to keep chat events off a connection the app uses for its own broadcasts.

In the browser, with Echo configured with `namespace: false`:

```js
useEcho(`chat.conversations.${id}`, ['MessageSent', 'MessagesRead', 'MessageReactionAdded', 'MessageReactionRemoved'], (event) => {
    // event.message, event.by, event.last_read_message_id, ...
});
```

Requests to the HTTP routes that carry an `X-Socket-ID` header leave that browser tab out of the broadcast, since it already has the change from the response. A malformed header is refused with a 400 before anything changes.

A `MessagesRead` receipt goes out when someone's read position moves (`POST /read`); sending a message moves the sender's read position without a separate receipt. Members who are removed stay subscribed until their page leaves the channel, so clients should leave `chat.conversations.{id}` when a `ParticipantsLeft` names their own user. A participant whose `kind` has characters a channel name can't hold (anything other than ASCII letters, digits, `_` and `-`) gets no personal channel.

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
| Reaction summaries | One query per message | One query for a whole page, with whether the viewer reacted |
| HTTP routes | Participant passed in the request; no membership checks | Logged-in user only; members only |
| Removing members | Any member can remove anyone | Leave-only by default; `admins` or `any_member` by config |

## Not ported yet

Per-message delete and flagging for one user, encrypted bodies, and a participant details hook. Each fits the new schema as an addition.

## Tests

```shell
cargo test
```

Tests run against SQLite with `refresh_database`, each in its own transaction. To run them on Postgres instead, point `TEST_DATABASE_URL` at a database the tests may create copies of:

```shell
TEST_DATABASE_URL=postgres://postgres:postgres@127.0.0.1/chat_test cargo test
```

CI runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and the tests on both SQLite and Postgres, and checks that the crate builds on Rust 1.99.

Note for 0.4: the `database` feature of `laravel-rust` does not compile on its own without a driver feature, so build this crate through `cargo test` or an application that picks a driver.
