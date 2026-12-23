# Changelog

All notable changes to this crate are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the crate
follows [Semantic Versioning](https://semver.org/) as Cargo applies it to
0.x versions: a minor bump (0.1 → 0.2) may break things, a patch bump won't.
Each new `laravel-rust` minor version means a new minor version here.

## [Unreleased]

### Added

- `examples/mobile`, a small Flutter app, and the token routes it uses in the
  demo. Building it corrected the guide on mobile apps: push notifications go
  to Firebase installation ids, and catching up waits for the subscriptions.
- A direct conversation with yourself, for notes: give the same participant
  twice to `Conversation::find_or_start_direct` or `NewConversation::direct`,
  or send the user's own id to `POST /conversations` with `direct: true`.
  There is one per participant, with one member, and it never counts as
  unread. It used to fail with `ChatError::InvalidDirectParticipants`.
- `Message::save_to_notes` and
  `POST /conversations/{id}/messages/{message}/save` copy a message, with its
  files, into the person's conversation with themselves. The copy outlives
  the original. `Message::saved_from` (a new nullable JSON column) says which
  message it was, who sent it and when, and the routes add
  `saved_from_details` for that sender. New errors:
  `ChatError::MessageNotFound` (404) and `ChatError::AlreadyInNotes` (422).
- `CHAT_TABLE_PREFIX` changes what the package's table and index names start
  with, for apps that already have tables named `chat_...`. It is read when
  the app is built, so set it where Cargo sees it (`[env]` in
  `.cargo/config.toml`), before the first migration. The app refuses to start
  when the value at run time is a different one. `TABLE_PREFIX` has the prefix
  in use.
- `CHAT_DATABASE_CONNECTION` puts the package's tables on a database
  connection of their own, for apps that want chat in another database. It is
  read when the app is built, as `CHAT_TABLE_PREFIX` is, and the app refuses
  to start when the value at run time is a different one or the app defines
  no such connection. `DATABASE_CONNECTION` has the one in use.
- Participants can have any id: `ParticipantRef::id` is now a
  `ParticipantId`, stored as text, so integer keys, UUIDs and string ids
  (a CRM contact, a Slack member, a phone number) all work, and a
  participant doesn't have to be a row in the app's database.
- Participant resolvers, one per kind, registered with
  `app.chat_participants().kind(..)`: an async closure or a type that
  implements `ParticipantResolver`. They check that participants exist
  before anyone is added (`ChatError::UnknownParticipant`), give the
  details the routes show, and can be wrapped in `cached(ttl, ..)`,
  `fail_open(..)` or replaced by `accept_if(..)`. A failing resolver
  refuses changes (`ChatError::ParticipantLookupFailed`, 503) unless it
  fails open. With no resolvers registered, anyone is accepted as before.
- A `meta` snapshot of each member's details on `chat_participants`, so
  member lists need no lookup (`CHAT_PARTICIPANT_META`, on by default), and
  `participants::refresh_meta` to update it after a rename.
- The `RefreshParticipantMeta` job (and `participants::refresh_stale_meta`)
  for apps to schedule: it refreshes snapshots older than a given age, in
  pages, one resolver call per kind per page. New `meta_refreshed_at`
  column on `chat_participants`.
- The `chat:missing-participants` console command lists members of
  conversations that their kind's resolver no longer finds, such as deleted
  users. It changes nothing. It asks past `cached(..)`, through the new
  `ParticipantResolver::resolve_uncached`.
- The `chat:clean-up-participants` console command cleans up the people that
  `chat:missing-participants` lists. `--remove` takes them out of their
  groups; `--anonymize` replaces them everywhere, messages included, with a
  random id of the kind `anonymized`, and deletes their snapshots, settings
  and last seen. It asks first unless given `--force`, and changes nothing
  when there are more than `--max` people (100).
  `participants::anonymize` does the same for people an app names, such as
  someone who just deleted their account.
- The HTTP routes take participants of any kind. `participant_ids` and
  `mentions` accept `{ "kind": "contact", "id": "c_81f2" }` next to plain ids
  (still of the user's own kind), and the routes that remove a member or set
  a role take `?kind=`. Users can add another kind only once the app allows
  it with `app.chat_participants().addable(kind, rule)`, where the rule is
  `by_anyone()` or an async closure that picks the ids a user may add. Others
  are refused with `ChatError::NotAllowedToAddParticipant` (403).
  `participants::check_addable` runs the rules in an app's own handlers.
- `broadcasting::channel_segment`, which writes a kind or id in the
  characters channel names allow.
- Apps can search messages with an engine of their own: implement
  `MessageSearchEngine` (search, index, remove) and register it with
  `app.chat_search_engine(..)`. Every result is still checked against the
  database, encrypted messages never reach the engine, and when it fails
  the database answers, or the search is refused
  (`ChatError::SearchUnavailable`, 503) if the engine asks for that. The
  queued `IndexMessages` job keeps the engine up to date, `IndexAllMessages`
  fills or repairs it, and `CHAT_SEARCH_WITH_ENGINE=false` switches searches
  back to the database.
- `LaravelSearch`, a ready-made engine behind the `laravel-search` feature,
  searches messages with the app's `SEARCH_ENGINE`: Meilisearch, Typesense,
  or one registered with `app.search().extend(..)`. Messages go there only
  once the app registers it with `app.chat_search_engine(LaravelSearch)`.

### Fixed

- `POST /conversations/{id}/messages` with files and an empty `body` field was
  refused with "The body field is required." It is now the same as leaving
  `body` out.
- Long messages (from about 9,900 characters) never reached open pages,
  because Reverb refuses requests over 10,000 bytes. They are now broadcast
  shortened, with `truncated: true`, and clients load the rest. The same goes
  for `BotReplyEnded` after a long reply and `ConversationUpdated` with a lot
  of `data`, and long pieces of a bot's
  streamed reply go out in several deltas. `CHAT_BROADCAST_MAX_BYTES` sets the
  limit.
- When about 200 people or more joined, left or were mentioned at once,
  nobody heard about it, for the same reason. The event is now broadcast in
  several parts, each naming some of them; listeners still get it once.
- People who send at the same moment no longer leave `last_message_id` on
  the older message, which showed the wrong inbox preview and kept a
  message unread. Sends to one conversation now take turns.
- A slow request that marks a conversation read, or clears it, no longer
  moves the position back past a newer one.
- On MySQL and MariaDB, sending or editing a very long message in emoji or
  another script than Latin, or a long one with `CHAT_ENCRYPT_MESSAGES` on,
  failed with a 500, because the column held 65,535 bytes. It is now a
  `MEDIUMTEXT`. Run the migrations on a fresh database to get it, or change
  the column yourself.
- On MySQL and MariaDB, counting unread messages read each conversation from
  its first message, so the inbox was slow for anyone in a very large group.
  It now starts at the person's read position.

### Changed

- Chat events are published to Reverb by the request that makes the change,
  not by a queue worker, which in a busy group could leave them seconds
  late. When Reverb is down or slow they go to the queue, to be tried again.
  Apps that set `BROADCAST_QUEUE_CONNECTION` or `BROADCAST_QUEUE` still have
  their workers publish them. `broadcast::fake()` records each publish by
  name, next to the event itself.
- Messages sent to a conversation at almost the same moment are published in
  the order of their ids, as long as one server process sends them. Clients
  should still sort by id.
- Lists that could grow without limit come in pages:
  - The inbox: `InboxOptions::before` takes the last entry's `cursor()`, and
    `GET /conversations` takes `before`, with a `cursor` on each entry.
  - `Conversation::public` takes a `ConversationPage`, `Message::most_flagged`
    a `FlaggedPage` and `Conversation::pinned_messages` a `MessagePage`.
    `GET /conversations/{id}/pins` takes `before` and `limit`, and lists 25
    by default.
  - `presence::contacts_presence` takes a limit. `GET /presence` and
    `GET /conversations/{id}/presence` take `limit`, 100 by default, and both
    list online people first.
- The inbox and the conversation routes show a conversation's first 10
  members, with a `participant_count`. `GET /conversations/{id}/participants`
  lists them all in pages (`Conversation::participants_page` and
  `participant_count` in Rust). The conversation routes also have the user's
  own membership, as `participant`.
- Presence changes of someone in more than 100 conversations are published by
  a queued job, so their heartbeat doesn't wait for it.
- Unread and unread-mention counts stop at 100 in each conversation
  (`MAX_UNREAD_COUNT`): in the inbox, `unread_count`,
  `unread_mention_count`, `total_unread` and `UnreadMessages`, whose
  subject then says "99+ new messages". The inbox counts only the
  conversations it lists.
- `NotifyUnread` loads what a group's members have in common once, and
  splits a group with more than 100 people to notify into several jobs. It
  has a new field, `membership_ids`; build one with `NotifyUnread::new`.
- Faster queries, with no change to any response:
  - Search on PostgreSQL finds rare words through the index, instead of
    reading every message to look for them.
  - Search on PostgreSQL looks further back for a common word that the newest
    messages don't have, instead of sorting every match.
  - Search on MySQL and MariaDB finds common words by reading the newest
    messages, instead of collecting every match on the site first: from 2 to
    4 seconds down to about 20 ms with 2 million messages. Searches for
    several very common words, which could fail with a 500, now work.
  - Search on MySQL and MariaDB also stays quick for a word that is common on
    the site but rare in the conversations of someone who can see over 20,000
    messages. It reads their messages back step by step, and uses the index
    only when that should be faster.
  - Message pages, unread counts and `NotifyUnread` stay quick on PostgreSQL
    in conversations with hundreds of thousands of messages.
  - Message pages load only the senders' memberships and count reactions in
    the database.
  - Checking the presence of some people no longer loads all contacts.
  - Members and mentions are checked and stored in bulk. The model event
    `Created` no longer fires for `Participant` and `Mention`; listen for
    `ParticipantsJoined` and `ParticipantsMentioned`.
  - New indexes for deleting messages, the public list and the snapshot
    refresh, and a flag count on messages for `Message::most_flagged`.
    These come in new migrations, so run `migrate`.
- `RefreshParticipantMeta` waits until a participant is due again after the
  resolver answered without details, updates unchanged snapshots in bulk,
  and queues another job when it has worked for about 20 seconds. It has a
  new field, `after_id`.
- Participant ids are strings in JSON (`messageable_id`, `sender_id`,
  `{ kind, id }`); the routes accept a string or a number.
- `messageable_id`, `sender_id` and `pinned_by_id` columns are strings of
  up to 191 characters, and the `*_type` columns up to 100. The existing
  migrations were changed in place, since 0.1.0 isn't released: run
  `migrate:fresh` on a development database made from an earlier main.
- Participant channels encode odd kinds and ids instead of leaving those
  participants without a channel.
- `ParticipantRef::key()` escapes `%`, `:` and `|`, and direct conversation
  keys longer than 255 characters are stored as a SHA-256 hash, so two
  pairs never share a key.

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
- A docs page on using the API from a mobile app: token sign-in, channel
  authorization without a session, push notifications, catching up after
  the app was in the background, and uploads.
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

- On MySQL and MariaDB, participants whose kind or id differed only in
  letter case or accents (`c_81f2` and `c_81F2`) counted as the same one, so
  each could open the other's conversations. The same went for reactions
  (`like` and `Like`), and on older MariaDB for any two emoji. These columns
  now compare exactly. The migrations that create them changed, so rebuild
  chat tables made from an earlier commit.
- On MySQL and MariaDB, a search for several words found messages with any
  one of them. Now every word must match, as on the other databases. Words
  of one or two letters are found too, which that index leaves out.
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
