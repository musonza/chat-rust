# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/) as Cargo applies it to
0.x versions: a minor bump (0.1 → 0.2) may break things, a patch bump won't.
Each new `laravel-rust` minor version means a new minor version here.

## [Unreleased]

## [0.1.0] - 2026-12-23

First release: chat for Laravel for Rust apps, built on `laravel-rust` 0.5
(beta), which needs Rust 1.99 or newer. The
[README](README.md#what-changed-from-the-php-package) lists what differs from
the PHP package, musonza/chat. The guides are in [`docs/`](docs).

### Conversations and participants

- Group and direct conversations, with one direct conversation per pair, and
  one with yourself for notes (`Conversation::find_or_start_direct`).
- Participants of any kind, with any id: integer keys, UUIDs or string ids.
  They don't have to be rows in the app's database.
- Participant resolvers, one per kind (`app.chat_participants().kind(..)`),
  that check people exist and give the names and avatars the routes show,
  with `cached`, `fail_open` and `accept_if`. A snapshot of each member's
  details is kept with the membership (`CHAT_PARTICIPANT_META`), and
  `RefreshParticipantMeta` keeps it fresh.
- `addable` rules for which kinds and which people a user may add over HTTP.
- `chat:missing-participants` lists members the app can no longer find, and
  `chat:clean-up-participants` removes or anonymizes them.
  `participants::anonymize` does so for one person.
- Admin and member roles. `CHAT_MEMBER_REMOVAL` decides who may remove (and,
  with `admins`, add) members, and only admins rename a group or replace its
  data.
- New members start at the moment they join, unless
  `CHAT_NEW_MEMBERS_SEE_HISTORY` is on.
- An inbox with unread counts, archiving, muting, conversations pinned to its
  top, and a list of public conversations.

### Messages

- Cursor paging, read positions, and unread counts that stop at 100
  (`MAX_UNREAD_COUNT`).
- Edit and unsend for the sender, within `CHAT_EDIT_WINDOW_MINUTES` when set,
  and `Message::remove` for moderators.
- Reactions, replies with previews, mentions with a mentions feed, and pinned
  messages.
- Attachments on any storage disk, served through signed links.
- Delete for yourself, clear a conversation, and save a message to your notes.
- Flagging, with a most-flagged queue for moderators.
- Message search: full-text on PostgreSQL, MySQL and MariaDB, and by word on
  SQLite. Apps can plug in an engine of their own (`MessageSearchEngine`), and
  `LaravelSearch`, behind the `laravel-search` feature, uses Meilisearch or
  Typesense.
- Optional encryption of message bodies at rest (`CHAT_ENCRYPT_MESSAGES`),
  which also keeps them out of the queue and the `log` broadcast connection.

### Live updates and notifications

- Someone who leaves or is removed hears nothing more, whatever their client
  does: the conversation moves to new channels (`channel_version`) that only
  members may join. Someone who joins hears nothing sent before, and edits are
  broadcast without their text, so they don't learn what older messages say.
- Events for every change, broadcast on private channels by the request that
  makes the change. The queue takes over when Reverb is down or slow.
- Typing indicators, online status and last seen, and a presence channel per
  conversation.
- One notification per burst of unread messages, by mail, SMS or Slack
  (`app.chat_notify_unread(..)`).

### Bots

- Bots that reply from a queued job, and can stream a reply as it is written
  (`BotTurn::stream`).

### HTTP and databases

- JSON routes that act as the logged-in user, described in `openapi.yaml`.
- SQLite, PostgreSQL, MySQL and MariaDB, through the `sqlite`, `postgres` and
  `mysql` features.
- `CHAT_TABLE_PREFIX` changes what the table names start with, and
  `CHAT_DATABASE_CONNECTION` puts the tables on a connection of their own.

### Examples

- `examples/demo`, a web app with a React front end and an assistant whose
  replies stream in, and `examples/mobile`, a small Flutter app that uses it.
