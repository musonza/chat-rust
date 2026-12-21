# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/) as Cargo applies it to
0.x versions: a minor bump (0.1 → 0.2) may break things, a patch bump won't.
Each new `laravel-rust` minor version means a new minor version here.

## [Unreleased]

### Added

- `Message::remove` for moderators: empties a message for everyone like an
  unsend, without the sender, membership or edit-window checks, and sets
  the new `removed_at` column. Removed messages leave `most_flagged` and
  broadcast `MessageRemoved`, which doesn't name the moderator.
- A docs site in `docs/` (mdBook): getting started, a guide per feature,
  recipes (a live inbox, infinite scroll, read receipts, typing and
  presence, a streaming Claude assistant, a slash-command bot, unread
  emails, app-posted messages, a moderation queue) and reference pages for
  configuration, routes, events and errors. Published to GitHub Pages from
  `main`.
- `ConversationUpdated` (after a rename or new data) and
  `ParticipantRoleChanged` events, broadcast on the conversation's channel,
  so open pages can show a group's new name and admins live.
- Attachments: `OutgoingMessage::attach` with `NewAttachment::upload` (a
  multipart upload) or `NewAttachment::bytes`, stored with the framework's
  storage on `CHAT_ATTACHMENTS_DISK` and reached through signed links
  (`Attachment::url`, `CHAT_ATTACHMENT_URL_MINUTES`). Images are detected
  by content and open inline; other files download. At most 10 files per
  message, each up to `CHAT_ATTACHMENT_MAX_KB`. A message with files may
  have an empty body. Unsending deletes the files. The send route takes
  `files[]` as `multipart/form-data`, message responses include
  `attachments`, and `GET .../messages/{message}/attachments/{attachment}`
  serves a file to members. `MessageSent` gains `attachments`. New table
  `chat_attachments`; new `ChatError` variants `TooManyAttachments` and
  `AttachmentTooLarge`.
- Replies: `OutgoingMessage::reply_to`, `Message::reply_to_id`,
  `Message::reply_count` and `Message::reply_counts`,
  `Conversation::replies_for` and `Conversation::reply_previews`, and
  `GET .../messages/{message}/replies`. Message responses include
  `reply_count` and a `reply_to` preview. New `ChatError` variant
  `InvalidReplyTarget`.
- Unread notifications: register an `UnreadNotifier` with
  `app.chat_notify_unread(..)` and members who leave a message unread for
  `CHAT_NOTIFY_AFTER_MINUTES` (default 10) get one `UnreadMessages`
  notification per burst of messages, by mail, SMS or Slack.
  `UnreadMessages` builds all three; `CHAT_NOTIFY_PREVIEWS` and
  `CHAT_CONVERSATION_URL` shape it. The queued job is `NotifyUnread`.
- Muting: `Conversation::mute` and `unmute`, with an optional end time, and
  `PUT` / `DELETE /conversations/{id}/mute`. Muted members are only
  notified about messages that mention them.
- Mentions: `OutgoingMessage::mention` and `mentions` (and `mentions` on the
  send route) store who a message mentions in a new `chat_mentions` table.
  `Message::mentions`, `Message::mentions_among`,
  `Conversation::unread_mention_count`, `mentions_of` and `GET /mentions`
  read them; inbox entries carry `unread_mention_count`. New event
  `ParticipantsMentioned`, broadcast on each mentioned member's channel.
- Pins: `Message::pin`, `unpin`, `is_pinned` and `pinned_among`, and
  `Conversation::pinned_messages`, in a new `chat_message_pins` table, with
  routes and the `MessagePinned` and `MessageUnpinned` events. Members pin
  conversations to the top of their own inbox with
  `Conversation::pin_for` and `unpin_for` (`PUT` / `DELETE
  /conversations/{id}/pin`). Message views carry `pinned` and `mentions`.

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
- Message search: `search_messages` with `MessageSearch`, and
  `Conversation::search_messages`, plus `GET /messages/search`. Full-text
  on PostgreSQL (web-search syntax, `CHAT_SEARCH_LANGUAGE`), MySQL and
  MariaDB; on SQLite, a match on every word. Leaves out what the searcher
  can't see, and encrypted messages, which can't be searched. New
  `ChatError::EmptySearch`.
- `Conversation::update_details_as` and `update_details`, with
  `ConversationChanges`.
- `CHAT_MAX_DATA_BYTES` caps the `data` of conversations and messages
  (default 16 KiB, `0` for no limit). New `ChatError::DataTooLarge`.
- Typing indicators from the server: `Conversation::typing` and
  `POST /conversations/{id}/typing` publish `ParticipantTyping` on the
  conversation's channel at once, with the sender checked as a member, so
  inboxes can show who is typing too.
- Online status and last seen: the `presence` module with `heartbeat`,
  `go_offline`, `presence_of` and `contacts_presence`, the `Presence` model
  and `PresenceStatus`, and `GET`/`POST`/`DELETE /presence` and
  `GET /conversations/{id}/presence`. Coming online and going offline
  publish `PresenceChanged` on each of the person's conversation channels.
  Only people who share a conversation see each other's status.
  `CHAT_ONLINE_SECONDS` (default 60) sets how long a heartbeat lasts.

### Changed

- A migration creates `chat_presences`; run `laravel migrate`.

- Migrations add `muted_at`, `muted_until`, `pinned_at` and
  `notified_through_message_id` to `chat_participants`, and create
  `chat_message_pins` and `chat_mentions`; run `laravel migrate`.
- `OutgoingMessage` has a `mentions` field and `InboxEntry` an
  `unread_mention_count` field.
- The inbox lists pinned conversations first.
- Unsending a message also unpins it and removes its mentions.

- A migration adds `edited_at` and `unsent_at` to `chat_messages`; run
  `laravel migrate`.
- `BotTurn` has private fields now, so build one with `BotTurn::new`.
- Only admins can rename a group or replace its data, through
  `PATCH /conversations/{id}` too (403 for other members, new
  `ChatError::NotAllowedToEditConversation`). Either person may still edit
  a direct conversation.
- A migration adds a full-text index on `chat_messages.body` on PostgreSQL,
  MySQL and MariaDB; run `laravel migrate`.
- A migration rebuilds the PostgreSQL search index (see Fixed); run
  `laravel migrate`. If you rebuilt it yourself for another
  `CHAT_SEARCH_LANGUAGE`, rebuild it again with the new expression in the
  README.

### Fixed

- A NUL character in a message body or search terms made PostgreSQL fail
  the request (500), and on SQLite hid the message from search. NUL
  characters are now dropped from bodies (on send and edit) and from search
  terms.
- On PostgreSQL, words after `<script>` or `<style>` in a message were left
  out of the search index, so "use the <script> tag to load app.js" was
  found only by "use". Search now reads `<` and `>` as spaces.
- Attachment names drop text-direction characters (which can make
  `exe.pdf` read as `fdp.exe`) and keep their extension when shortened to
  255 characters. A claimed type that isn't a bare `type/subtype`, such as
  an empty string or one with line breaks, is no longer stored; parameters
  such as `; charset=utf-8` are dropped.
- With broadcasts on the `sync` queue, an event for many channels (adding
  300 members reaches 301) was published to Reverb one channel at a time.
  It now goes in requests of up to 100 channels: 4 instead of 301.
- With broadcasts on the `sync` queue, a failed publish (say Reverb is
  down) no longer fails a change that is already saved, or stops bots and
  other listeners from hearing about it. The error is reported instead.
  In this setup `broadcast::fake()` also records each publish by name, next
  to the event itself.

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
