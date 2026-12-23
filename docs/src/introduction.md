# musonza-chat

Conversations, participants and messages for [Laravel for Rust](https://laravel.com/rust) apps: direct messages and groups, live updates over Reverb, typing indicators, read receipts, replies, attachments, mentions, pins, search, unread emails, and bots whose replies stream in as they are written.

It runs on your server and works with any client: a web page, or an iOS, Android, Flutter or React Native app. The demo below happens to be a web app; [Use it from a mobile app](getting-started/mobile-apps.md) covers the rest.

![The demo app: Bob in a group, with Ada the bot's reply streaming in and Alice typing](images/demo.png)

It is a Rust take on the PHP package [musonza/chat](https://github.com/musonza/chat), not a line-by-line port. If you know that package, [Coming from the PHP package](reference/php-package.md) lists what changed.

> **Status: early.** Built against `laravel-rust` 0.4 (beta), whose APIs may still change. The crate's public API uses `laravel-rust` types, so each new `laravel-rust` minor version means a new minor version of this crate, and you upgrade the two together. Needs Rust 1.99 or newer.

## What you get

- **A Rust API** on `Conversation`, `Message` and friends, for your own handlers, jobs and seeders.
- **A JSON API** you mount under your own prefix and login, acting as the logged-in user. Members only: anyone else gets a 404. Described in an OpenAPI 3.1 spec.
- **Live updates** on private Reverb channels, with a presence channel per conversation for who's online and typing.
- **Bots**: implement one trait, and the package decides when the bot is addressed and sends its reply from a queued job. Replies can stream in token by token.
- **Unread notifications** by mail, SMS or Slack, one per burst of messages, with per-member muting.
- **Safe defaults**: typed errors with HTTP statuses, members can only leave groups unless you allow more, new members don't see old history, attachments are served through signed links, and bodies can be encrypted at rest.

## Where to start

- New here? Follow [Installation](getting-started/installation.md), then [Your first conversation](getting-started/first-conversation.md).
- Want to see it working first? [Run the demo](getting-started/demo.md), a full Laravel for Rust app with a React front end.
- Building a mobile app? [Use it from a mobile app](getting-started/mobile-apps.md) covers token sign-in, live updates and push notifications.
- Building a feature? The [recipes](recipes/live-inbox.md) are complete, copyable solutions to common chat features.
- Working with a coding agent? [Give it these docs](getting-started/coding-agents.md) and the rules on that page.
- Looking up a setting, route or event? See the [reference](reference/configuration.md).

The API docs for every type are on [docs.rs](https://docs.rs/musonza-chat) once the crate is published; until then, run `cargo doc --open --features sqlite` in the repository.
