# musonza-chat for Laravel for Rust

Conversations, participants and messages for [Laravel for Rust](https://laravel.com/rust) apps. A Rust take on [musonza/chat](https://github.com/musonza/chat), not a line-by-line port.

It runs on your server and works with any client: a web page, or an iOS, Android, Flutter or React Native app, through JSON routes and live updates over WebSockets. See [Use it from a mobile app](docs/src/getting-started/mobile-apps.md), and [`examples/mobile`](examples/mobile) for a small Flutter app that does.

> Status: early. Built against `laravel-rust` 0.5 (beta), whose APIs may still change. This crate's public API uses `laravel-rust` types, so each new `laravel-rust` minor version means a new minor version of this crate (0.1 → 0.2), and you upgrade the two together.

Needs Rust 1.99 or newer.

**[Read the guide](https://musonza.github.io/chat-rust/)** for getting started, a guide per feature, recipes (a live inbox, read receipts, typing indicators, a Claude assistant, unread emails, a moderation queue and more) and reference pages. Its source is in [`docs/`](docs). For coding agents there is an [`llms.txt`](https://musonza.github.io/chat-rust/llms.txt), and [rules to paste into your app's `AGENTS.md`](docs/src/getting-started/coding-agents.md).

See it running in [the demo app](examples/demo), a web app that is one example of a client: an inbox, live messages, typing indicators, read receipts, edit and unsend, and a bot whose replies stream in, from Claude when you give it an API key.

![The demo app, with a bot's reply streaming in](examples/demo/screenshot.png)

## Install

```shell
cargo add musonza-chat --features postgres   # or sqlite, or mysql
```

The feature turns on the matching `laravel-rust` database driver. If your app already enables that driver on `laravel-rust` itself, you can leave the feature out.

```rust
// src/app.rs
Application::configure()
    .with_providers(|providers| {
        providers.add(musonza_chat::ChatServiceProvider);
    })
```

Then `laravel migrate` creates `chat_conversations`, `chat_participants`, `chat_messages`, `chat_reactions`, `chat_message_deletions`, `chat_message_flags` and a few more. If your app already has tables with such names, choose [another prefix](#table-names) first.

### Table names

The package's tables start with `chat_`. To use another prefix, set `CHAT_TABLE_PREFIX` before you first run `laravel migrate`:

```toml
# .cargo/config.toml
[env]
CHAT_TABLE_PREFIX = "support_chat_"
```

Table names are compiled into the app, so set this where Cargo sees it, not in `.env`. If the running app has a different value from the one it was built with, it refuses to start. The prefix can have up to 24 lowercase letters, digits and `_`, and can't start with a digit. To change it later, rename the tables and indexes yourself in a migration. SQL in your own code can use `musonza_chat::TABLE_PREFIX`.

### A separate database

The package uses the app's default database connection. To keep the chat tables in another database, define a connection in the app's database configuration and name it in `CHAT_DATABASE_CONNECTION`, in `.cargo/config.toml` like the prefix. A transaction can't cover both databases, and neither can a join. See [Use a separate database](https://musonza.github.io/chat-rust/getting-started/installation.html#use-a-separate-database-optional).

### Participants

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
use musonza_chat::{Conversation, InboxOptions, Message, MessagePage, NewConversation, OutgoingMessage, inbox};
use serde_json::json;

// Group and direct conversations
let mut team = NewConversation::group([&alice, &bob, &carol]).name("Team").start().await?;
let mut dm = Conversation::find_or_start_direct(&alice, &bob).await?;
let mut notes = Conversation::find_or_start_direct(&alice, &alice).await?;   // notes to self

// Messages
dm.send(&alice, "Hello").await?;
team.send(&bob, OutgoingMessage::text("photo.jpg").kind("image").data(json!({ "url": url }))).await?;

// Reading
let page = dm.messages_for(&bob, MessagePage::latest(25)).await?;        // newest first
if let Some(oldest) = page.last() {
    let older = dm.messages_for(&bob, MessagePage::before(oldest.id, 25)).await?;
}
let unread = dm.unread_count(&bob).await?;                              // stops at 100: show "99+"
dm.mark_read(&bob).await?;

// Members, history, archive
team.add_participants(&[dave.participant_ref()]).await?;
team.remove_participants(&[carol.participant_ref()]).await?;
dm.clear(&bob).await?;      // hides history for Bob only
dm.archive(&bob).await?;

// Inbox: pinned conversations first, then most recent activity, with unread
// and unread-mention counts
let entries = inbox(&bob, InboxOptions::default()).await?;              // next page: before: Some(last.cursor())
team.pin_for(&bob).await?;          // to the top of Bob's inbox only
team.mute(&bob, None).await?;       // no unread notifications, except mentions

// Reactions: one of each per person per message
let message = &page[0];
message.react(&bob, "👍").await?;
message.toggle_reaction(&bob, "🎉").await?;
let summary = message.reaction_summary(&bob).await?;        // [{ reaction, count, reacted }]
let ids: Vec<i64> = page.iter().map(|m| m.id).collect();
let by_message = Message::reaction_summaries(&ids, &bob).await?; // a whole page in one query

// Mentions: the app resolves @names, the package stores who was mentioned
team.send(&alice, OutgoingMessage::text("@bob can you check?").mention(&bob)).await?;
let mentioned = team.unread_mention_count(&bob).await?;
let feed = musonza_chat::mentions_of(&bob, MessagePage::latest(25)).await?;

// Pinned messages, for everyone in the conversation
message.pin(&bob).await?;
let pinned = team.pinned_messages(&carol, MessagePage::latest(25)).await?;   // most recently pinned first

// Edit and unsend: only the sender, while still a member
let mut mine = dm.send(&alice, "Helo").await?;
mine.edit(&alice, "Hello").await?;     // sets edited_at
mine.unsend(&alice).await?;            // empties it for everyone, keeps its place

// Delete for me: gone from Bob's messages and unread counts, still there for everyone else
message.delete_for(&bob).await?;
message.restore_for(&bob).await?;   // undo

// Save to notes: a copy, files included, in Bob's conversation with himself
let copy = message.save_to_notes(&bob).await?;    // copy.saved_from says where it came from

// Flagging: one report per person, optional reason, not on your own messages
message.flag(&bob, Some("spam")).await?;
message.unflag(&bob).await?;
let queue = Message::most_flagged(2, FlaggedPage::first(50)).await?; // flagged by 2+ people, most flagged first
```

Set `CHAT_EDIT_WINDOW_MINUTES` to limit how long after sending a message can be edited or unsent (default: no limit). An unsent message stays in the timeline with an empty `body`, no `data`, no reactions and `unsent_at` set, so clients can show "message unsent" in its place; it no longer counts as unread, and bots never see it. Flags on it stay, but its text is gone, so moderators who need the text should act on `MessageFlagged` when it arrives.

### Replies and threads

```rust
let question = team.send(&alice, "Lunch?").await?;
let answer = team.send(&bob, OutgoingMessage::text("Yes").reply_to(question.id)).await?;

question.reply_count().await?;                                        // 1
let counts = Message::reply_counts(&ids).await?;                       // a whole page in one query
let thread = team.replies_for(&alice, question.id, MessagePage::latest(25)).await?; // newest first
let previews = team.reply_previews(&alice, &page).await?;              // what each reply answers
```

A reply carries `reply_to_id` and stays in the main timeline too, so clients can show it as a quote (WhatsApp style) or hide replies and open a thread (Slack style). A reply must be to a message in the same conversation that the sender can see and that wasn't unsent. Reply counts leave out unsent replies. A preview is only given for a message the viewer can see, so a reply doesn't leak history from before someone joined.

### Attachments

```rust
use musonza_chat::NewAttachment;

// In a handler, from a multipart upload
team.send(&alice, OutgoingMessage::text("The plan").attach(NewAttachment::upload(&file))).await?;

// Or bytes the app made itself, such as a bot's chart
team.send(&bot, OutgoingMessage::text("").kind("image").attach(NewAttachment::bytes(png, "chart.png"))).await?;

for file in message.attachments().await? {
    let link = file.url().await?; // signed, expires after CHAT_ATTACHMENT_URL_MINUTES
}
```

Files are written with the framework's storage to `CHAT_ATTACHMENTS_DISK` (the default disk when unset), under `chat/{conversation_id}/` with random names, and reached through signed links that expire (`CHAT_ATTACHMENT_URL_MINUTES`, default 30). Keep the disk private: the default `local` disk is, and signs its links with `APP_KEY`; an S3 disk gives presigned links. A message with files may have an empty body, carries at most 10 files, and each file can be at most `CHAT_ATTACHMENT_MAX_KB` (default 10240; `0` turns the package's limit off, leaving the app's upload limit).

Whether a file is an image is read from its contents, not its name or claimed type. JPEG, PNG, GIF and WebP images open in the browser; every other file, SVG included, downloads as `application/octet-stream`, so an uploaded page can't run on your domain. File names are kept for display only, as the last path segment without control or text-direction characters (which can make `exe.pdf` read as `fdp.exe`), at most 255 characters with the extension kept. A claimed type is kept only as a bare `type/subtype`. Unsending a message deletes its files. Attachments aren't encrypted by `CHAT_ENCRYPT_MESSAGES`; use an encrypted bucket if you need that.

Listen for `MessageFlagged` to alert moderators. There is no moderation route, since who may moderate is up to the application: build one on `Message::most_flagged` and `message.flags()`, and act with `message.remove()`, which empties a message for everyone like an unsend but checks nothing (not the sender, their membership or the edit window), so call it only after your own moderator check. A removed message also gets `removed_at`, so clients can say "removed by a moderator"; it leaves `most_flagged`, keeps its flags for the record, and broadcasts `MessageRemoved`, which doesn't say who removed it.

## Mentions and pins

Mentions are stored as data, not parsed from the text: only the app knows its usernames, so it resolves `@bob` to a participant and passes it with `OutgoingMessage::mention` (or `mentions` on the send route, with ids or `{ kind, id }` values). Mentions of people outside the conversation, and of the sender, are dropped. Each mentioned member gets a `ParticipantsMentioned` broadcast on their own channel, an unread mention count in their inbox, and an entry in `mentions_of` (`GET /mentions`); mentions also get through a mute. Editing a message leaves its mentions as they were; unsending removes them.

Any member who can see a message can pin or unpin it, for everyone (`MessagePinned`, `MessageUnpinned`). Unsending a message unpins it. Pinning a conversation is personal: it moves that conversation to the top of the member's own inbox and nobody else's. Pinned conversations count towards the inbox `limit`.

## Unread notifications

Tell people about messages they haven't read, by email, SMS or Slack, after the messages sit unread for a while. The package knows participants only as a `ParticipantRef`, so you register a notifier that finds the user and sends `UnreadMessages`, a ready-made Laravel for Rust notification that already builds the email, the text message and the Slack message:

```rust
use laravel::notification::{self, Mail, Notification};
use musonza_chat::{RegistersUnreadNotifier, UnreadMessages};

impl Notification<User> for UnreadMessages {
    type Channels = Mail; // or (Mail, Sms, Slack), with channels() to follow each user's settings
}

// src/app.rs
.with_services(|app| {
    app.chat_notify_unread(|unread: UnreadMessages| async move {
        if let Some(user) = User::find(unread.recipient.id.parse::<i64>()?).await? {
            notification::to(&user).send(unread).await?;
        }
        Ok(())
    });
})
```

After each message a queued job waits `CHAT_NOTIFY_AFTER_MINUTES` (default 10) and then notifies every member who still hasn't read it. One notification covers everything they haven't read, so a burst of messages leads to one email, and the next comes only when newer messages arrive. Nobody hears about their own messages, registered bots are never notified, and members who muted the conversation (`conversation.mute(&who, until)`, or `PUT /conversations/{id}/mute` with optional `minutes`) only hear about messages that mention them.

`UnreadMessages` carries the recipient, the conversation, `unread_count`, `mentioned`, up to five of the newest unread messages with plain-text bodies, the senders' [details](#participant-details) and a link, so you can build your own wording or templates instead. Its `subject()` reads like "3 new messages in Trip" or "Ada mentioned you in Trip". `unread_count` stops at 100, and the subject then says "99+ new messages".

When more than 100 people in a group need telling, the job queues one job per 100 of them, so a large group doesn't hit the queue worker's timeout.

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_NOTIFY_AFTER_MINUTES` | `10` | How long a message sits unread before its recipients are notified |
| `CHAT_NOTIFY_PREVIEWS` | `true` | Quote messages in notifications. Turn it off to keep message text out of email, SMS and Slack, for example with `CHAT_ENCRYPT_MESSAGES` on |
| `CHAT_CONVERSATION_URL` | empty | A link to put in notifications, with `{conversation}` for the id, such as `https://example.com/chat/{conversation}` |

Read state is the signal: someone with the conversation open marks it read and isn't notified. The delay needs a real queue connection (`database`, Redis or SQS); the `sync` queue runs jobs at once and ignores delays.

## Adding and removing members

By default members can only leave a group; nobody can remove someone else. Set `CHAT_MEMBER_REMOVAL` to change that:

| Value | Who can remove another member | Who can add people |
| --- | --- | --- |
| `leave_only` (default) | Nobody | Any member |
| `admins` | Admins of the conversation. Whoever starts a group (`NewConversation::created_by`, or the user who calls `POST /conversations`) is its first admin, and admins can promote others | Admins only, so a removed member can't be added straight back by a friend |
| `any_member` | Any member, as in the PHP package | Any member |

An unknown value stops the app from booting. In code, `conversation.remove_participant_as(&actor, &target, rule)` and `conversation.add_participants_as(&actor, &people, rule)` apply the rule, while `remove_participants` and `add_participants` are unchecked for the app's own trusted code.

People added to a group start at the moment they join: messages sent before then are hidden from them, as if they had cleared the conversation. Someone removed and added back doesn't see what was said while they were out. Set `CHAT_NEW_MEMBERS_SEE_HISTORY=true` to show new members the whole history instead (it is still marked read).

Who can be added at all is up to the resolver for each participant kind; see [Participant details](#participant-details).

Only admins can rename a group or replace its `data`: `conversation.update_details_as(&actor, ConversationChanges::new().name("Trip"))` checks, and `update_details` is unchecked for trusted code. In a direct conversation either person may. A group started without `created_by`, or whose admins have all left, has no admin, so only your own code can change it; promote someone with `set_role_unchecked` if you need to.

The `data` of a conversation or message may be at most `CHAT_MAX_DATA_BYTES` as JSON (default 16384, 16 KiB; `0` for no limit). Larger values are refused with `ChatError::DataTooLarge` (a 422 from the routes), whether they come through the routes or your own code.

Without a [resolver](#resolvers-who-exists-and-who-they-are) for a participant's kind, the routes accept any id of that kind, whether or not it belongs to someone. Register one to refuse unknown ids. By default users can add anyone of their own kind and nobody of another; [`addable`](#who-users-may-add) rules change both. Nobody is asked whether they want to be added, so rate-limit conversation creation.

## Searching messages

```rust
use musonza_chat::{MessageSearch, search_messages};

// Everything Alice can see, newest first
let hits = search_messages(&alice, MessageSearch::new("dinner friday").limit(20)).await?;
// The next page
let more = search_messages(&alice, MessageSearch::new("dinner friday").before(hits.last().unwrap().id)).await?;
// One conversation
let hits = conversation.search_messages(&alice, "dinner", MessagePage::latest(20)).await?;
```

Search leaves out what the searcher can't see in their timeline: conversations they're not in, messages from before they cleared a conversation, messages they deleted for themselves, and unsent messages. Results come newest first, and paging uses `before`, as with `messages_for`.

How terms match depends on the database:

| Database | Matching |
| --- | --- |
| PostgreSQL | Full-text search on a GIN index the migrations add, with web-search syntax: `"exact phrase"`, `or`, `-word`. Words are stemmed with `CHAT_SEARCH_LANGUAGE` (default `english`; use `simple` for no stemming, or another PostgreSQL text search configuration such as `german`) |
| MySQL / MariaDB | The `FULLTEXT` index the migrations add: messages that contain every word, ignoring case. That index leaves out common English words such as `the`, so they are ignored, and words of one or two letters, which are looked for in the messages themselves |
| SQLite | No full-text index: messages that contain every word, ignoring ASCII case. It reads every message the person can see, so it suits small apps, development and tests |

The PostgreSQL index is built with the `CHAT_SEARCH_LANGUAGE` set when the migration runs. If you change it later, rebuild the index in a migration of your own, or search falls back to reading every row:

```sql
drop index chat_messages_body_fulltext;
create index chat_messages_body_fulltext on chat_messages
    using gin ((to_tsvector('simple', coalesce(translate("body", '<>', '  '), ''))));
```

**Encrypted messages can't be searched.** With `CHAT_ENCRYPT_MESSAGES` on, bodies are ciphertext in the database, so search leaves those messages out. Messages stored before encryption was turned on stay searchable. They are never handed to a search engine you plug in either. If you need both, index the plain text in a search engine of your own (for example from a `MessageSent` listener) and accept that the engine then holds it.

**To use a search engine instead of the database**, register one with `app.chat_search_engine(..)`. `LaravelSearch`, behind the `laravel-search` feature, works with Meilisearch and Typesense; for any other, implement `MessageSearchEngine`. The engine only suggests message ids, which are checked against the database, so it can't show anyone a message they may not see. If it fails, the database answers. The [search guide](https://musonza.github.io/chat-rust/guides/search.html#plugging-in-a-search-engine) covers setup, filling the engine and switching over.

## Encrypting messages

Set `CHAT_ENCRYPT_MESSAGES=true` to encrypt message bodies at rest with the app's `APP_KEY` (default off). New messages are encrypted before they are stored, and an `is_encrypted` column records which ones are, so messages stored before you turned it on stay readable.

Everything the crate returns (`send`, `messages_for`, the HTTP routes) carries plain text in `body`. A message you load with your own query still holds ciphertext; call `message.decrypt()?` (or `Message::decrypt_all(&mut page)?`) once on it.

Only `body` is encrypted. Message `data`, conversation names and data, reactions and flag reasons are stored as sent.

A broadcast that goes to the queue, because you gave broadcasts one or because Reverb is down, would put a message's plain text in the jobs table. With encryption on, `MessageSent` never does: it is only ever published straight to the broadcast connection. If that fails, the error is reported and the send still succeeds; clients see the message when they next load the conversation. `MessageEdited` carries no text.

The app refuses to boot with encryption on and no usable `APP_KEY`. Keys listed in `APP_PREVIOUS_KEYS` still decrypt older messages after a key rotation, but losing every key that encrypted a message makes it unreadable.

## Participant details

A participant is a kind and an id: `ParticipantRef::new("user", 42)`. The id is a `ParticipantId`, stored as text, so it can be an integer key, a UUID or any string, and the participant doesn't have to be a row in your database at all: a contact in a CRM, a Slack member or a phone number works the same way.

```rust
ParticipantRef::new("user", 42);                 // an integer key
ParticipantRef::new("user", user.uuid);          // a UUID (with the `uuid` feature, or `.to_string()`)
ParticipantRef::new("contact", "c_81f2");         // someone in another service
ParticipantRef::new("phone", "+263771234567");    // no record anywhere
```

`ParticipantId::from(42)` and `ParticipantId::from("42")` are the same id. JSON always carries ids as strings (`"messageable_id": "42"`), so large integer keys reach JavaScript intact; the HTTP routes accept a number or a string. Use `id.parse::<i64>()` (or your key type) to get your key back. Ids are at most 191 characters, kinds at most 100, and neither may be empty or hold control characters.

### Resolvers: who exists, and who they are

Register a resolver per kind. The package then checks every participant before they join a conversation, and asks the resolver for the names and avatars it shows:

```rust
use musonza_chat::participants::{accept_if, cached, fail_open};
use musonza_chat::{ParticipantId, RegistersParticipantKinds, Resolved};

Application::configure()
    .with_services(|app| {
        app.chat_participants()
            // The app's users: one query for the whole batch.
            .kind("user", |ids: Vec<ParticipantId>| async move {
                let ids: Vec<i64> = ids.iter().filter_map(|id| id.parse().ok()).collect();
                let users = User::query().filter(User::id.is_in(ids)).get().await?;
                Ok(users
                    .into_iter()
                    .map(|u| (u.id.into(), json!({ "name": u.name, "avatar": u.avatar_url })))
                    .collect::<Resolved>())
            })
            // Contacts in another service: cached for five minutes, and let
            // through unchecked while the service is down.
            .kind("contact", fail_open(cached(Duration::from_secs(300), crm_contacts)))
            // Phone numbers: the shape is all there is to check.
            .kind("phone", accept_if(|id: &ParticipantId| is_e164(id.as_str())));
    })
```

A resolver gets a batch of ids of one kind, without duplicates, and returns the ones that exist, each with its details (`null` for none). Any id it leaves out doesn't exist, and adding it fails with `ChatError::UnknownParticipant` (422). The HTTP routes add the details to every participant (`details`) and message (`sender_details`).

- **No resolvers registered:** every well-formed participant is accepted, and details come from the `ParticipantDetails` hook below.
- **Some registered:** a kind without a resolver is refused, except your registered [bots](#bots).
- **A resolver fails:** by default the change is refused with `ChatError::ParticipantLookupFailed` (503), so nobody unchecked gets in. Wrap it in `fail_open(..)` to report the error and let the ids through instead. Reads never fail: a failing resolver just gives no details.
- **`cached(ttl, resolver)`** keeps what the resolver finds in the app's default cache and asks only for ids it doesn't have. Ids it didn't find aren't cached, so new people show up at once.

For a resolver you want to test or reuse, implement the trait on a type:

```rust
use musonza_chat::{ParticipantId, ParticipantResolver};
use musonza_chat::participants::ResolveFuture;

struct SlackMembers { client: SlackClient }

impl ParticipantResolver for SlackMembers {
    fn resolve<'a>(&'a self, _kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        Box::pin(async move { self.client.users_info(ids).await })
    }
}
```

Call `musonza_chat::participants::check(&people).await?` to run the same check in your own code, and `musonza_chat::participant_details(people).await?` for details in your own responses.

### Who users may add

A resolver says who exists. It doesn't say who a user may reach, so over the HTTP routes users can only add participants of their own kind until you allow more. Give each other kind a rule:

```rust
use musonza_chat::participants::by_anyone;

app.chat_participants()
    .kind("contact", crm_contacts)
    // Each user can add the contacts they own.
    .addable("contact", |me: ParticipantRef, ids: Vec<ParticipantId>| async move {
        crm::owned_by(&me.id, ids).await
    })
    // Everyone can add any bot.
    .addable("bot", by_anyone());
```

A rule gets the logged-in user and a batch of ids of its kind, and returns the ones that user may add. Clients then name a contact with its kind, and can mix it with plain ids, which are of the user's own kind:

```json
{ "participant_ids": [{ "kind": "contact", "id": "c_81f2" }], "direct": true }
```

- Adding anyone the rule leaves out fails with `ChatError::NotAllowedToAddParticipant` (403), and nobody is added. The answer is the same whether or not they exist, so clients can't use it to look for ids.
- Whoever adds a participant can see their details. Use `by_anyone()` only for kinds whose names every user may see.
- A rule for the users' own kind limits that too, for example to people in the same company.
- Rules apply when users start conversations and add members over HTTP. A direct conversation that already exists still opens. Your own calls to `NewConversation` and `add_participants` skip them; run `participants::check_addable(&me, &people).await?` in handlers of your own that take participants from a client.

### Snapshots

When someone joins a conversation, what their resolver returned is stored with the membership as `meta`, so member lists and inboxes show names without calling the resolver. Snapshots don't follow later changes by themselves. When someone renames themselves, call `musonza_chat::participants::refresh_meta(&[who]).await?`, for example from a listener on your own user-updated event. To catch changes you don't hear about, such as names edited in another service, schedule the refresh job:

```rust
use musonza_chat::RefreshParticipantMeta;

.with_schedule(|schedule, _| {
    // Snapshots older than a day, 500 memberships per resolver call.
    schedule.job(RefreshParticipantMeta::default()).daily();
    // Or: RefreshParticipantMeta::older_than(Duration::from_secs(6 * 3600)).batch_size(200)
})
```

It pages through memberships whose snapshot is older than the given age, asks each kind's resolver about a page's participants in one call (through `cached` where you used it), and updates every membership of the people it finds. Participants a resolver no longer finds, or has no details for, keep their snapshot and are asked about again once the age has passed; kinds whose resolver fails are tried again next run. A job that has worked for about 20 seconds queues another for the rest, so a large table doesn't hit the queue worker's timeout. Nothing runs unless you schedule it; `musonza_chat::participants::refresh_stale_meta(age, batch_size)` does the same work inline. Set `CHAT_PARTICIPANT_META=false` to keep no snapshots and always ask the resolvers.

### People the app can no longer find

Someone can disappear from your app after they joined a conversation, such as a deleted user. Their memberships and messages stay. This command lists the members of conversations whose resolver no longer finds them:

```sh
laravel chat:missing-participants
```

```text
┌──────┬────┬────────────┬───────────────┐
│ Kind ┆ Id ┆ Name       ┆ Conversations │
╞══════╪════╪════════════╪═══════════════╡
│ user ┆ 42 ┆ Bob Moyo   ┆ 3             │
│ user ┆ 57 ┆ Carol Dube ┆ 1             │
└──────┴────┴────────────┴───────────────┘
Participants checked: 3. Not found: 2.
```

The name comes from their snapshot. This command only lists people; the next section has the one that changes something. `--kind user` checks one kind, `--json` writes the list as JSON (with the whole snapshot as `meta`), and `--batch-size` sets how many ids a resolver gets at a time (500 unless you say otherwise, 1,000 at most).

It asks the resolvers past `cached(..)`, so someone deleted a minute ago is listed too. A resolver of your own that keeps a cache can do the same by implementing `ParticipantResolver::resolve_uncached`. When a resolver fails, nobody it was asked about is listed, also with `fail_open`; the command says so, goes on with the other kinds and exits with status 1. Kinds without a resolver are counted but not checked, and registered bots are left out. People who are no longer in any conversation, but whose messages remain, aren't checked.

#### Cleaning them up

Look at the list first: a resolver with a bug, or one that leaves out people who are only suspended, makes them look deleted. Then choose what happens to them:

```sh
laravel chat:clean-up-participants --remove
laravel chat:clean-up-participants --anonymize
```

| | `--remove` | `--anonymize` |
|---|---|---|
| Groups | They leave, and `ParticipantsLeft` is sent | They stay a member, as nobody in particular |
| Direct conversations | Unchanged, since those always keep both people | They stay the other person, as nobody in particular |
| Their messages, reactions, mentions, pins and flags | Still under their id | Under the new, random id |
| Their name snapshot and membership settings | Deleted with the memberships | Deleted |
| When they were last seen | Kept | Deleted |
| Can be undone | By adding them again | No |

Both show who it is about and ask first. `--force` skips the question, for a scheduled run. When more than 100 people would be cleaned up, nothing changes, because that many can also mean that a resolver is wrong; `--max 500` raises the limit. `--kind` and `--batch-size` work as above, and people whose resolver failed are left alone. The command exits with status 1 when it changed nothing because of the question or the limit, and when a resolver failed.

Someone anonymized becomes a participant of the kind `anonymized` with a random id, the same one everywhere, so a conversation still reads as one between the same people. They have no details, so show a label of your own for that kind, or register a resolver that names them all:

```rust
app.chat_participants().kind("anonymized", |ids: Vec<ParticipantId>| async move {
    Ok(ids
        .into_iter()
        .map(|id| (id, json!({ "name": "Deleted user" })))
        .collect::<Resolved>())
});
```

Anonymizing doesn't read what people wrote. Message text and `data`, files, conversation names and the reasons given with flags stay, even where they name someone. Backups, logs and your own tables are also yours to deal with.

People who already left every conversation aren't found by either command, and `--remove` makes that so for people who were only in groups. If their messages should become anonymous too, use `--anonymize` instead of `--remove`, not after it. To do it as soon as someone deletes their account, whatever conversations they are in or have left, call it from your own code, in a queued job because it reads the whole messages table:

```rust
musonza_chat::participants::anonymize(&[ParticipantRef::new("user", user_id)]).await?;
```

### The details hook

Kinds without a resolver get details from the `ParticipantDetails` hook, if you bind one. It predates resolvers and doesn't check that anyone exists:

```rust
use musonza_chat::{DetailsMap, ParticipantDetails, ParticipantRef, details_fn};

app.instance_as::<dyn ParticipantDetails>(details_fn(|people: Vec<ParticipantRef>| async move {
    let ids: Vec<i64> = people.iter().filter(|p| p.kind == "user").filter_map(|p| p.id.parse().ok()).collect();
    let users = User::query().filter(User::id.is_in(ids)).get().await?;
    Ok(users
        .into_iter()
        .map(|u| (ParticipantRef::new("user", u.id), json!({ "name": u.name })))
        .collect::<DetailsMap>())
}));
```

## Bots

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

### Streaming replies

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

`ApiTokens` stands for a guard you write that finds the user from a token; [Use it from a mobile app](docs/src/getting-started/mobile-apps.md) has one. For a web page on the same domain, mount the routes in `routing.web(...)` behind `Authenticate` instead.

| Method | Path | Does |
| --- | --- | --- |
| GET | `/conversations?archived=&before=&limit=` | Inbox, pinned conversations first, with unread and unread-mention counts, each conversation's first 10 members and `participant_count`. Pass the last entry's `cursor` as `before` for the next page |
| POST | `/conversations` | Start a group (`participant_ids`, `name`, `public`, `data`) or a direct conversation (`direct: true`, one participant, which may be the user; an existing one comes back with 200) |
| GET | `/conversations/{id}` | Conversation, my membership (`participant`), the first 10 members, `participant_count`, unread count |
| PATCH | `/conversations/{id}` | Rename or replace data (`name`, `data`); admins only in a group |
| GET | `/conversations/{id}/participants?after=&limit=` | Members in the order they joined; pass the last `id` as `after` for the next page |
| POST | `/conversations/{id}/participants` | Add members (`participant_ids`, checked by each kind's resolver); admins only when `CHAT_MEMBER_REMOVAL=admins` |
| DELETE | `/conversations/{id}/participants/{participant}?kind=` | Leave, or remove a member if the removal rule allows |
| PUT | `/conversations/{id}/participants/{participant}/role?kind=` | Admins set `role` to `admin` or `member` |
| GET | `/messages/search?q=&conversation_id=&before=&limit=` | Search messages I can see, newest first, across my conversations or in one |
| GET | `/conversations/{id}/messages?before=&limit=` | Messages newest first, each with reactions, `flagged` (by me), `attachments` (with signed `url`s), `reply_count`, a `reply_to` preview, `pinned` and `mentions`; ones I deleted are left out |
| POST | `/conversations/{id}/messages` | Send (`body`, `type`, `data`, `reply_to_id`, `mentions`: members). Send as `multipart/form-data` with `files[]` to attach files; without a `type`, that makes an `image` message when every file is an image, and a `file` message otherwise |
| GET | `/conversations/{id}/messages/{message}/replies?before=&limit=` | Replies to a message, newest first |
| GET | `/conversations/{id}/messages/{message}/attachments/{attachment}` | The file itself, for members who can see the message (when a signed link has expired) |
| POST | `/conversations/{id}/read` | Mark read |
| POST | `/conversations/{id}/clear` | Clear history for me |
| POST / DELETE | `/conversations/{id}/archive` | Archive / unarchive for me |
| PUT / DELETE | `/conversations/{id}/mute` | Mute for me (optional `minutes`, otherwise until unmuted) / unmute |
| PUT / DELETE | `/conversations/{id}/pin` | Pin to the top of my inbox / unpin |
| GET | `/conversations/{id}/pins?before=&limit=` | Pinned messages, most recently pinned first |
| POST / DELETE | `/conversations/{id}/messages/{message}/pin` | Pin / unpin a message for everyone |
| GET | `/mentions?before=&limit=` | Messages that mention me, newest first, across my conversations |
| POST | `/conversations/{id}/typing` | Tell the others I'm typing (`typing`, default `true`; `false` when I stop) |
| GET | `/conversations/{id}/presence?limit=` | Online status and last seen of up to `limit` members (100 by default), online first |
| GET | `/presence?limit=` | Online status and last seen of up to `limit` people I share a conversation with (100 by default), online first |
| POST / DELETE | `/presence` | Heartbeat: keep me online for `CHAT_ONLINE_SECONDS` / go offline now |
| POST | `/conversations/{id}/messages/{message}/reactions` | React (`reaction`) |
| DELETE | `/conversations/{id}/messages/{message}/reactions/{reaction}` | Remove my reaction |
| PATCH | `/conversations/{id}/messages/{message}` | Edit my message (`body`) |
| POST | `/conversations/{id}/messages/{message}/unsend` | Unsend my message for everyone |
| DELETE | `/conversations/{id}/messages/{message}` | Delete the message for me only |
| POST | `/conversations/{id}/messages/{message}/restore` | Undo a delete for me |
| POST | `/conversations/{id}/messages/{message}/save` | Copy the message, with its files, into my conversation with myself; returns the copy, with `saved_from` and `saved_from_details` |
| POST / DELETE | `/conversations/{id}/messages/{message}/flag` | Flag (optional `reason`, up to 500 characters) / withdraw my flag |

Where a route takes participants (`participant_ids`, `mentions`), each is an id of the logged-in user's kind, as a string or a number, or `{ "kind": "contact", "id": "c_81f2" }` for anyone else. In a path, add `?kind=contact`. Users can add participants of other kinds once you [allow it](#who-users-may-add).

[`openapi.yaml`](openapi.yaml) describes every route, its inputs, responses and errors as an OpenAPI 3.1 spec, ready for Swagger UI, Redoc or a client generator. Set its server URL to wherever you mount the routes.

Every route needs a logged-in user, and conversation routes need that user to be a member: anyone else gets a 404, so conversation ids can't be probed. Unlike the PHP routes, clients never say who they are in the request body; the sender is always the logged-in user.

Errors are a `ChatError` enum with HTTP statuses attached (403 when an action needs a member, an admin or the message's sender, 409 for a duplicate direct conversation, 422 for invalid input), so handlers can return them with `?`. The routes check membership first and answer strangers with 404, so they only see the 403s as members. New variants may be added in minor versions, so match it with a `_` arm.

Events, dispatched after each change commits: `ConversationStarted`, `ConversationUpdated`, `ParticipantRoleChanged`, `ParticipantsJoined`, `ParticipantsLeft`, `MessageSent`, `MessageEdited`, `MessageUnsent`, `MessageRemoved`, `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`, `MessageDeletedForParticipant`, `MessageRestoredForParticipant`, `MessagePinned`, `MessageUnpinned`, `ParticipantsMentioned`, `MessageFlagged`, `MessageUnflagged`, and the [typing and presence](#typing-and-online-status) events `ParticipantTyping` and `PresenceChanged`, which aren't stored and are published at once rather than queued.

## Live updates

Every event except `ConversationStarted`, `MessageFlagged` and `MessageUnflagged` also broadcasts over the app's broadcast connection ([Reverb](https://reverb.laravel.com)), on private channels:

| Channel | Who may subscribe | Events |
| --- | --- | --- |
| `chat.conversations.{id}.{channel_version}` | Members of the conversation | `MessageSent` (with the whole message), `MessageEdited`, `MessageUnsent`, `MessageRemoved`, `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`, `MessagePinned`, `MessageUnpinned`, `ParticipantsJoined`, `ParticipantsLeft`, `ConversationUpdated` (a new name or data), `ParticipantRoleChanged`, `ParticipantTyping`, `PresenceChanged` (when a member comes online or goes offline), and a bot's [streamed reply](#streaming-replies) |
| `chat.presence.{id}.{channel_version}` (presence) | Members of the conversation | Who has the conversation open, and typing indicators as client events |
| `chat.participants.{kind}.{id}`, such as `chat.participants.user.42` (kind and id written with `broadcasting::channel_segment`, so `ada.l@example.com` becomes `ada=2El@example=2Ecom`) | That participant only | `ParticipantsJoined` and `ParticipantsLeft` for conversations they were added to or removed from, so an inbox can pick up a new conversation; `MessageDeletedForParticipant` and `MessageRestoredForParticipant`, so their other devices hide or show the message; `ParticipantsMentioned` when a message mentions them |

`channel_version` is a number on the conversation, in every response that has one: `GET /conversations` (as `conversation.channel_version`), `GET /conversations/{id}` and so on. It goes up when members change, and clients then have to subscribe again: see [When members change](https://musonza.github.io/chat-rust/guides/live-updates.html#when-members-change).

Register the authorization handlers with the app's channels, using the same user type as the routes:

```rust
.with_routing(|routing, _| {
    routing.channels(|channel| {
        musonza_chat::broadcasting::channels::<User>(channel);
    });
})
```

That endpoint, `POST /broadcasting/auth`, needs a session. Clients that sign in with a token need [a route behind your token guard](docs/src/getting-started/mobile-apps.md#2-mount-the-routes-and-the-channels).

Then set `BROADCAST_CONNECTION=reverb` and the `REVERB_*` variables as in the [broadcasting guide](https://github.com/laravel/rust-framework/blob/0.x/docs/broadcasting.md). Until then broadcasts go to `discard`, the framework's default. Set `CHAT_BROADCAST=false` to keep chat events off a connection the app uses for its own broadcasts.

Live updates don't wait for a queue worker: the request (or job) that makes a change publishes it to Reverb once the change is saved, and messages in a conversation go out in the order they were sent. If Reverb is down, or takes more than two seconds, the change still succeeds, and the update goes to your queue for a worker to try again for a few seconds. With the `sync` queue, which can't try again, the error is reported instead. Either way, clients catch up when they next load the conversation.

If you'd rather have workers publish everything, name a queue for broadcasts with `BROADCAST_QUEUE` or `BROADCAST_QUEUE_CONNECTION`. Give it workers of its own: each update is then a job to store, claim and delete, and in a busy group one worker can fall seconds behind. Several servers or workers can publish two messages in the wrong order, so clients should keep messages sorted by `id`.

In the browser, with Echo configured with `namespace: false`:

```js
useEcho(`chat.conversations.${id}.${channelVersion}`, ['MessageSent', 'MessagesRead', 'MessageReactionAdded', 'MessageReactionRemoved'], (event) => {
    // event.message, event.by, event.last_read_message_id, ...
});
```

### Typing and online status

The package answers three questions, each its own way:

- **Who is typing?** `conversation.typing(&me, true)` (`POST /conversations/{id}/typing`) publishes `ParticipantTyping { conversation_id, participant, typing }` on the conversation's channel straight away, leaving out the sender's tab. The server checks membership and fills in `participant` from the logged-in user, so nobody can type as someone else, and inboxes, which listen on every conversation's channel, can show "typing…" in the list too. Nothing is stored.
- **Who is online?** Each open app sends a heartbeat, `presence::heartbeat(&me)` (`POST /presence`), about every half `CHAT_ONLINE_SECONDS` (60 by default). Someone counts as online until that long after their latest one, or until `presence::go_offline` (`DELETE /presence`) when they close the app or sign out. Coming online and going offline publish `PresenceChanged { participant, online, last_seen_at, online_until }` on the channel of every conversation they are in. A tab that dies without a word just stops sending heartbeats, so clients show someone as offline once `online_until` passes. Someone with two tabs open who closes one shows as offline until the other's next heartbeat.
- **When was someone last seen?** `presence::presence_of(&me, people)` and `presence::contacts_presence(&me, 100)` (`GET /presence`, `GET /conversations/{id}/presence`) return a `PresenceStatus` with `online` and `last_seen_at`. Only people who share a conversation with the viewer are included, so strangers' habits stay private.

```js
// While the app is open.
const beat = () => axios.post('/api/chat/presence');
beat();
const timer = setInterval(beat, 25_000);
addEventListener('pagehide', () => fetch('/api/chat/presence', { method: 'DELETE', keepalive: true }));

// At most every few seconds while the user types, and once with false when they stop or send.
axios.post(`/api/chat/conversations/${id}/typing`, { typing: true });

useEcho(`chat.conversations.${id}.${channelVersion}`, ['ParticipantTyping', 'PresenceChanged'], (event) => {
    // event.participant, event.typing; or event.online, event.last_seen_at, event.online_until
});
```

Bots don't send heartbeats or typing events; their `BotReplyStarted` serves as their typing indicator.

Each conversation also has a presence channel, `chat.presence.{id}.{channel_version}`, that only members may join, for "who has this conversation open right now". Reverb tells everyone on it who else is there. Each member appears as `{ kind, id, details }`, with `details` from your [participant details](#participant-details) hook, under the id `kind:id` (such as `user:42`):

```js
const { channel } = useEchoPresence(`chat.presence.${id}.${channelVersion}`);

useEffect(() => {
    channel()
        ?.here((members) => setHere(members))
        .joining((member) => setHere((all) => [...all, member]))
        .leaving((member) => setHere((all) => all.filter((m) => m.id !== member.id)));
}, [channel]);
```

Members on it can also whisper to each other without a round trip to your app, such as a cheaper typing indicator for very large groups. Whispers come from the browser, so treat them as hints: trust the sender's id from the presence member list, not from the whisper.

Requests to the HTTP routes that carry an `X-Socket-ID` header leave that browser tab out of the broadcast, since it already has the change from the response. A malformed header is refused with a 400 before anything changes.

`MessageEdited` says which message changed, not what it says now, because members who joined after that message may not see it. Load it with `GET /conversations/{id}/messages?before={message id + 1}&limit=1`, if it is on screen, and check the `id` of what comes back.

Reverb refuses requests over 10,000 bytes, so a `MessageSent` or `BotReplyEnded` for a longer message (about 9,000 characters, fewer with many quotes, line breaks or emoji) goes out shortened: `truncated: true` in the event, the first 1,000 characters in `message.body`, `null` in `message.data`, and an empty `attachments` if they don't fit either. Load the whole message with `GET /conversations/{id}/messages?before={message id + 1}&limit=1`. A `ConversationUpdated` with too much `data` leaves it out and says `truncated` too. When too many people join, leave or are mentioned at once for one event, several go out, each with some of them. If your server accepts more (`REVERB_MAX_REQUEST_SIZE`), raise `CHAT_BROADCAST_MAX_BYTES` with it.

One server process publishes a conversation's messages in the order of their ids. With several processes, or when Reverb was down and an event went out later from the queue, messages can arrive in another order. Keep them sorted by `id`, rather than adding each new one at the end.

A `MessagesRead` receipt goes out when someone's read position moves (`POST /read`); sending a message moves the sender's read position without a separate receipt.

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
| New members | Could see the whole backlog as unread | Start at the moment they join (or see the history, marked read, with `CHAT_NEW_MEMBERS_SEE_HISTORY`) |
| Errors | Generic exceptions | Typed `ChatError` with HTTP statuses |
| Reaction summaries | One query per message | One query for a whole page, with whether the viewer reacted |
| HTTP routes | Participant passed in the request; no membership checks | Logged-in user only; members only |
| Removing members | Any member can remove anyone | Leave-only by default; `admins` (who then also control adding) or `any_member` by config |
| Encrypted bodies | `encrypt_messages` config | `CHAT_ENCRYPT_MESSAGES`, with the same `is_encrypted` hybrid mode, and a boot check for a missing key |
| Participant keys | Eloquent morphs with integer keys; every participant is a model in the app's database | Any id (integer, UUID or string), stored as text; participants can live outside the app, such as CRM contacts or phone numbers |
| Participant details | `getParticipantDetails()` per model, called once per participant | One batched resolver call per kind, which also checks the participant exists before they join, with optional caching, a per-kind choice to refuse or allow when it fails, and a stored snapshot so member lists need no lookup |
| Bots | Any model can be a participant; replying is up to the app | A `Bot` trait: the package decides when a bot is addressed and sends its reply from a queued job |
| Delete for one user | A flag on that user's notification row, which only exists for messages sent while they were a member | A row only when someone deletes; undoable; excluded from unread counts too |
| Attachments | A message type and your own `data`; storing files is up to the app | Files stored with the framework's storage, signed expiring links, images detected by content, deleted on unsend |
| Replies | Not supported | `reply_to_id`, reply counts for a page in one query, thread pages, and previews that respect hidden history |
| Editing and unsending | Not supported | The sender edits (`edited_at`) or unsends for everyone (a placeholder stays), with an optional time limit |
| Streaming bot replies | Not supported | `turn.stream()` shows a reply as it is written, then saves it once |
| Typing and online status | Not supported | Server-checked typing events that reach inboxes too, online status and last seen from heartbeats (shown only to people who share a conversation), and a presence channel per conversation for who has it open |
| Editing group details | Any member can rename a group or change its data | Admins only, and `data` is capped at `CHAT_MAX_DATA_BYTES` |
| Search | Not supported | Full-text search on PostgreSQL, MySQL and MariaDB, a word-match fallback on SQLite, or a search engine you plug in |
| Mentions | Not supported | Stored per mentioned member, with unread mention counts, a mentions feed and a broadcast to whoever was mentioned |
| Pins | Not supported | Pinned messages for everyone in a conversation, and conversations pinned to the top of one member's inbox |
| Offline notifications | Not supported | `UnreadMessages` by mail, SMS or Slack after a delay, one per burst of messages, with per-member muting |
| Flagging | A boolean on each recipient's notification row, no reason, nothing for moderators | One row per report with an optional reason, no flagging your own messages, `MessageFlagged` event, a most-flagged queue, and `remove()` for moderators |

## Tests

```shell
cargo test
```

Each test runs against its own in-memory SQLite database. To run them on Postgres instead, point `TEST_DATABASE_URL` at a database the tests may create copies of:

```shell
TEST_DATABASE_URL=postgres://postgres:postgres@127.0.0.1/chat_test cargo test
```

A `mysql://` or `mariadb://` URL works too, with a user who may create and drop databases. Each test then empties a numbered copy, such as `chat_test_1`, and commits what it writes, because MySQL's full-text search only finds committed messages.

The suite includes fuzz tests for search and attachments (`tests/fuzz_*.rs`) and broadcasting load tests (`tests/load_broadcasting.rs`, against a stand-in Reverb). Both run small by default. For a longer run, set `FUZZ_CASES` and `FUZZ_SEED` (a failing case prints its seed), and `CHAT_LOAD_SCALE`; `--nocapture` shows the load timings:

```shell
FUZZ_CASES=5000 FUZZ_SEED=42 cargo test --test fuzz_search --test fuzz_attachments
CHAT_LOAD_SCALE=10 cargo test --test load_broadcasting -- --nocapture
```

On each push, CI runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the tests on SQLite. Once a pull request has the `full tests` label, it also runs the tests on Postgres, MySQL and MariaDB, checks that the crate builds on Rust 1.99, packages it with `cargo publish --dry-run --features sqlite`, and tests the demo. Every Monday it runs all of that on `main`, plus the fuzz tests with a fresh seed and the load tests at ten times their size.

To build the crate on its own, pick a driver: `cargo build --features sqlite`. `laravel-rust`'s `database` feature doesn't compile without one.

## Security

See [SECURITY.md](SECURITY.md) to report a vulnerability privately.

## License

MIT. See [LICENSE](LICENSE).
