# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/) as Cargo applies it to
0.x versions: a minor bump (0.1 → 0.2) may break things, a patch bump won't.
Each new `laravel-rust` minor version means a new minor version here.

## [Unreleased]

### Added

- Edit and unsend: `Message::edit` and `Message::unsend`, for the sender
  only, with `PATCH /conversations/{id}/messages/{message}` and
  `POST .../unsend`. Edits set `edited_at`; an unsent message keeps its
  place with an empty body and `unsent_at` set, drops out of unread counts
  and bot history, and loses its reactions. `CHAT_EDIT_WINDOW_MINUTES`
  limits how long after sending either is allowed. New events
  `MessageEdited` and `MessageUnsent`, broadcast on the conversation's
  channel. New `ChatError` variants `NotYourMessage`, `MessageUnsent` and
  `EditWindowClosed`.
- Streaming bot replies: `BotTurn::stream` returns a `ReplyStream` that
  publishes `BotReplyStarted`, `BotReplyStatus`, `BotReplyDelta` and
  `BotReplyEnded` to the conversation's channel as the reply is written.
- A presence channel per conversation, `chat.presence.{id}`, for who has a
  conversation open and for typing indicators (client whispers). Members
  join with their participant details.
- `BotTurn::new`, for testing bots.
- `openapi.yaml`, an OpenAPI 3.1 spec for the JSON routes, shipped with the
  crate. A test keeps it in step with the routes.
- Rustdoc for every public item, enforced with `missing_docs`.

### Changed

- A migration adds `edited_at` and `unsent_at` to `chat_messages`; run
  `laravel migrate`.
- `BotTurn` has private fields now, so build one with `BotTurn::new`.

## [0.1.0]

First release, built on `laravel-rust` 0.4 (beta).

- Group and direct conversations, with one direct conversation per pair.
- Messages with cursor paging, read positions, unread counts and an inbox.
- Reactions, delete for yourself, and flagging with a most-flagged queue.
- Member roles, with `CHAT_MEMBER_REMOVAL` deciding who may remove (and,
  with `admins`, add) members. New members start at the moment they join
  unless `CHAT_NEW_MEMBERS_SEE_HISTORY` is on.
- Optional encryption of message bodies at rest (`CHAT_ENCRYPT_MESSAGES`).
- Live updates over the app's broadcast connection, on private channels.
- A participant details hook for names and avatars.
- JSON routes that act as the logged-in user.
- Bots that reply from a queued job.
- `sqlite`, `postgres` and `mysql` features that pick the database driver.
