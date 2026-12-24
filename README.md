# musonza-chat

[![crates.io](https://img.shields.io/crates/v/musonza-chat)](https://crates.io/crates/musonza-chat) [![docs.rs](https://img.shields.io/docsrs/musonza-chat)](https://docs.rs/musonza-chat) [![License: MIT](https://img.shields.io/crates/l/musonza-chat)](LICENSE)

**Add chat to your [Laravel for Rust](https://laravel.com/rust) app.** Direct messages, groups, live updates, attachments, search and bots, stored in your own database and served from your own app.

From the maintainer of [musonza/chat](https://github.com/musonza/chat), the chat package for Laravel in PHP, and redesigned for Rust. It feels like the rest of the framework: a service provider, migrations, events, queued jobs, notifications and Reverb. You bring the users, the login and the interface.

> **Early access.** 0.1 is the first release, and `laravel-rust` itself is in beta. Expect breaking changes between minor versions, and test it against your own needs before you rely on it.

**[Try the live demo](https://musonza-chat-demo-production-tb3klj.laravel.cloud/login)**: pick a sample person and start chatting, no account needed. You get your own copy of the sample chats, and "Get your private link" gives you a link to open it in an incognito window or send to a friend, to watch messages arrive live. Anyone with that link can read your copy, so keep it to test messages. Everything resets daily at 04:00 UTC.

[![The demo app: a group chat with read receipts, a typing indicator and a bot's reply streaming in](examples/demo/screenshot.png)](https://musonza-chat-demo-production-tb3klj.laravel.cloud/login)

*The [demo app](examples/demo), built with this crate. It also runs on your machine with SQLite and needs no accounts or API keys.*

## Quick start

You need a Laravel for Rust app with a database, and Rust 1.99 or newer.

**1. Add the crate**, with the feature for your database: `postgres`, `mysql` (also for MariaDB) or `sqlite`.

```shell
cargo add musonza-chat --features postgres
```

**2. Register the service provider** in `src/app.rs`:

```rust
Application::configure()
    .with_providers(|providers| {
        providers.add(musonza_chat::ChatServiceProvider);
    })
    // ...
```

**3. Let your users chat**, in `src/models/user.rs`:

```rust
use musonza_chat::{Messageable, ParticipantRef};

impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id)
    }
}
```

**4. Create the tables:**

```shell
laravel migrate
```

**5. Send a message** from a handler, a job or a command, where `alice` and `bob` are two of your users:

```rust
use musonza_chat::{Conversation, MessagePage};

let mut chat = Conversation::find_or_start_direct(&alice, &bob).await?;
chat.send(&alice, "Hello, Bob!").await?;

let unread = chat.unread_count(&bob).await?; // 1
let messages = chat.messages_for(&bob, MessagePage::latest(25)).await?;
```

Next, [mount the JSON routes and turn on live updates](https://musonza.github.io/chat-rust/getting-started/api-and-live-updates.html) so a web page or a phone can use it.

## What you get

| Feature | What it covers |
| --- | --- |
| **[Messaging](https://musonza.github.io/chat-rust/guides/messages.html)** | Direct and group conversations, replies, reactions, mentions, pins, editing, unsending, read positions, unread counts, and flagging for moderators |
| **[Participants](https://musonza.github.io/chat-rust/guides/participant-details.html)** | Users, bots, or people who aren't in your database, such as CRM contacts. Group admins, and rules for who may add whom |
| **[Live updates](https://musonza.github.io/chat-rust/guides/live-updates.html)** | Every change over Reverb on private channels, with typing indicators, who's online and last seen |
| **[Notifications](https://musonza.github.io/chat-rust/guides/notifications.html)** | Email, SMS or Slack for messages left unread, one per burst, with muting per conversation |
| **[Search](https://musonza.github.io/chat-rust/guides/search.html)** | Full-text on PostgreSQL, MySQL and MariaDB, simple word matching on SQLite, or Meilisearch, Typesense or an engine of your own |
| **[Attachments](https://musonza.github.io/chat-rust/guides/attachments.html)** | Files on any storage disk, served through signed links that expire |
| **[Bots](https://musonza.github.io/chat-rust/guides/bots.html)** | Implement one trait. Replies come from a queued job and can stream in as they are written, such as [from Claude](https://musonza.github.io/chat-rust/recipes/claude-assistant.html) |

All of it is available from Rust. The JSON routes cover what users do; moderation tools and bots stay in your own code.

## Documentation

- **[The guide](https://musonza.github.io/chat-rust/)**: getting started, a page per feature, recipes with full code, and reference pages for [settings](https://musonza.github.io/chat-rust/reference/configuration.html), [routes](https://musonza.github.io/chat-rust/reference/http-routes.html), [events](https://musonza.github.io/chat-rust/reference/events.html) and [errors](https://musonza.github.io/chat-rust/reference/errors.html). The source is in [`docs/`](docs/src/SUMMARY.md).
- **[OpenAPI spec](openapi.yaml)**: every JSON route, for Swagger UI or a client generator.
- **[Mobile example](examples/mobile)**: a small Flutter app, with a [guide](https://musonza.github.io/chat-rust/getting-started/mobile-apps.html) for iOS, Android, Flutter and React Native.
- **Coding agents**: [`llms.txt`](https://musonza.github.io/chat-rust/llms.txt), and [rules to paste into your app's `AGENTS.md`](https://musonza.github.io/chat-rust/getting-started/coding-agents.html).
- **[Rust API docs](https://docs.rs/musonza-chat)** on docs.rs.
- **[Coming from the PHP package](https://musonza.github.io/chat-rust/reference/php-package.html)**: what changed, and how to move an app across.

## Versions

| musonza-chat | laravel-rust | Rust | Databases |
| --- | --- | --- | --- |
| 0.1 | 0.5 | 1.99 or newer | PostgreSQL, MySQL, MariaDB, SQLite |

This crate's API uses `laravel-rust` types, so each new `laravel-rust` minor version needs a new minor version of this crate. Upgrade the two together. [CHANGELOG.md](CHANGELOG.md) lists what changed.

## Security

- **Access:** the JSON routes act as the logged-in user and check membership on every conversation. Anyone else gets a 404.
- **Live updates** go to the people who are members when something is sent. Once someone leaves or is removed through the package, nothing sent afterwards reaches them, whatever their client does. An update sent just before that, and still waiting in a queue, can. New members get only what is sent after they join, unless you set `CHAT_NEW_MEMBERS_SEE_HISTORY=true`, which lets them read everything from before too. [SECURITY.md](SECURITY.md) lists the exceptions.
- **Who can be added:** until you say otherwise, users can add anyone of their own kind, and ids aren't checked. Register a [resolver](https://musonza.github.io/chat-rust/guides/participant-details.html#resolvers-who-exists-and-who-they-are), narrow it with [`addable` rules](https://musonza.github.io/chat-rust/guides/participant-details.html#who-users-may-add), and rate-limit starting conversations.
- **Encryption at rest** is optional and covers message bodies only, not attachments, names, `data` or reactions. It isn't end-to-end: your app holds the key, and clients, Reverb and bots get plain text. Encrypted messages can't be searched. [What it covers](https://musonza.github.io/chat-rust/guides/encryption.html).
- **Moderation** is up to you: `Message::remove` checks nothing, so call it only after your own check.

Report a vulnerability privately, as [SECURITY.md](SECURITY.md) describes.

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) has how to run the tests.

## License

[MIT](LICENSE)
