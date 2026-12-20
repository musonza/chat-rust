# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/) as Cargo applies it to
0.x versions: a minor bump (0.1 → 0.2) may break things, a patch bump won't.
Each new `laravel-rust` minor version means a new minor version here.

## [Unreleased]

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
