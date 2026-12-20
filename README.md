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

## Encrypting messages

Set `CHAT_ENCRYPT_MESSAGES=true` to encrypt message bodies at rest with the app's `APP_KEY` (default off). New messages are encrypted before they are stored, and an `is_encrypted` column records which ones are, so messages stored before you turned it on stay readable.

Everything the crate returns (`send`, `messages_for`, the HTTP routes) carries plain text in `body`. A message you load with your own query still holds ciphertext; call `message.decrypt()?` (or `Message::decrypt_all(&mut page)?`) once on it.

The app refuses to boot with encryption on and no usable `APP_KEY`. Keys listed in `APP_PREVIOUS_KEYS` still decrypt older messages after a key rotation, but losing every key that encrypted a message makes it unreadable.

## Participant details

The crate only knows participants as a type and an id. To show names and avatars, bind a `ParticipantDetails` hook; the HTTP routes then add `details` to every participant (in conversations and inbox entries) and `sender_details` to every message:

```rust
use musonza_chat::{DetailsMap, ParticipantDetails, ParticipantRef, details_fn};

Application::configure()
    .with_services(|app| {
        app.instance_as::<dyn ParticipantDetails>(details_fn(|people: Vec<ParticipantRef>| async move {
            let ids: Vec<i64> = people.iter().filter(|p| p.kind == "user").map(|p| p.id).collect();
            let users = User::query().filter(User::id.is_in(ids)).get().await?;

            Ok(users
                .into_iter()
                .map(|u| (ParticipantRef::new("user", u.id), json!({ "name": u.name, "avatar": u.avatar_url })))
                .collect::<DetailsMap>())
        }));
    })
```

The hook gets every participant a response mentions in one call, without duplicates, so it can load them in one query. Anyone it leaves out gets `null`, which is also what everyone gets until you bind a hook. For your own responses, `musonza_chat::participant_details(people).await?` calls the same hook. You can also implement the `ParticipantDetails` trait on a struct instead of using `details_fn`.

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
| GET | `/conversations?archived=&limit=` | Inbox with unread counts and each conversation's participants |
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

Events, dispatched after each change commits: `ConversationStarted`, `ParticipantsJoined`, `ParticipantsLeft`, `MessageSent`, `MessageReactionAdded`, `MessageReactionRemoved`.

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
| Encrypted bodies | `encrypt_messages` config | `CHAT_ENCRYPT_MESSAGES`, with the same `is_encrypted` hybrid mode, and a boot check for a missing key |
| Participant details | `getParticipantDetails()` per model, called once per participant | One batched hook call per response, added to participants and message senders |

## Not ported yet

Per-message delete and flagging for one user, and broadcasting over Reverb. Each fits the new schema as an addition.

## Tests

```shell
cargo test
```

Tests run against SQLite with `refresh_database`, each in its own transaction.

Note for 0.4: the `database` feature of `laravel-rust` does not compile on its own without a driver feature, so build this crate through `cargo test` or an application that picks a driver.
