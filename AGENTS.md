# Notes for coding agents

`musonza-chat` is a Laravel for Rust package: conversations, participants, messages, reactions, mentions, pins, muting and unread notifications, per-user delete and flagging, live broadcasting, encryption at rest, a participant details hook, JSON routes and bots. It is a redesign of the PHP package musonza/chat, not a line-by-line port; the README's "What changed" table records the deliberate differences.

## Build and test

- Needs Rust 1.99 or newer (`laravel-rust` 0.5 requires it).
- Run `cargo test`. Set `TEST_DATABASE_URL=postgres://...` to run them on Postgres, or `mysql://...` or `mariadb://...`, where each test gets a new database and commits (`tests/common/mysql.rs` says why). Tests use SQLite by default with `refresh_database`, each in its own in-memory database (a shared file makes them fail now and then with "database is locked"), and the `sync` queue, so queued work (such as bot replies) runs inline.
- `LaravelSearch` and its tests need `--features laravel-search`. `TEST_MEILISEARCH_HOST` and `TEST_TYPESENSE_HOST` (with `TYPESENSE_API_KEY`) point them at real servers, as CI does; without them those two tests pass without checking anything.
- Each push runs only quick checks (`.github/workflows/ci.yml`): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the tests on SQLite. Run fmt and clippy before pushing.
- Everything else (Postgres, MySQL, MariaDB, the search engines, Rust 1.99, the package and the demo) is in `full-tests.yml`, which runs once a pull request has the `full tests` label. Add the label when the pull request is ready to merge, not before, because each later push runs it all again, and merge only once it passes. Changes to nothing but Markdown and `docs/` need no label.
- `cargo build` on its own fails: the `database` feature of `laravel-rust` 0.5 needs a driver feature. Use `cargo build --features sqlite` (or `postgres`, `mysql`); tests get one from the dev-dependency.
- `cargo publish` needs `--features sqlite` so its verify build has a driver. CI runs `cargo publish --dry-run --features sqlite`.
- `#![warn(missing_docs)]` is on, and CI turns warnings into errors: document every public item.
- `CHAT_TABLE_PREFIX=support_ cargo test` runs the tests with other table names, as CI does. The prefix is compiled in, so this rebuilds the crate.
- `CHAT_DATABASE_CONNECTION=chat cargo test` puts the chat tables on a second database (in-memory SQLite, or `TEST_CHAT_DATABASE_URL`). CI runs it with the app on SQLite and the chat tables on Postgres, and with both on MySQL.
- `openapi.yaml` describes the routes in `src/http.rs`. Change it with any route, input or response change; `tests/openapi.rs` fails when the two list different routes.
- Public enums are `#[non_exhaustive]`; HTTP handlers and their request and view types stay private to `src/http.rs`.
- Record user-visible changes in CHANGELOG.md under Unreleased.
- `laravel-rust` is a beta. Check its source in `~/.cargo/registry` rather than guessing at an API.

## Layout

- `src/models/`: `Conversation`, `Participant` (also mute and conversation pins), `Message`, `Reaction`, `MessageDeletion`, `MessageFlag`, `Attachment`, `MessagePin` (message pins), `Mention` (mentions and the mentions feed).
- `src/attachments.rs`: `NewAttachment`, limits, and writing files to the storage disk.
- `src/search.rs`: message search; full-text on PostgreSQL/MySQL, a word-match fallback on SQLite. `src/search/mysql.rs` holds the MySQL and MariaDB side. `src/search/engine.rs` holds the `MessageSearchEngine` trait apps implement to search with an engine of their own, and `src/search/indexing.rs` the jobs that keep it up to date. `src/search/framework.rs` (feature `laravel-search`) is the ready-made `LaravelSearch` engine on the framework's search layer.
- `src/http.rs`: routes that act as the logged-in user; non-members get 404. `src/http/pins_and_mutes.rs` holds the mute, pin and mentions routes. `openapi.yaml` documents them all.
- `src/notifications.rs`: the `UnreadNotifier` hook, `UnreadMessages` (a ready-made notification) and the delayed `NotifyUnread` job. `notified_through_message_id` on participants makes one notification per burst.
- `src/presence.rs`: online status and last seen from heartbeats (`chat_presences`, the `Presence` model); `PresenceChanged` goes to every conversation channel of the person. Typing is `Conversation::typing` (`ParticipantTyping`). Both publish at once (`#[event(broadcast(immediately))]`) and report a failed publish instead of returning it. `src/http/presence.rs` holds their routes.
- `src/participants.rs`: per-kind `ParticipantResolver`s (`app.chat_participants()`), `check` (run before anyone joins), the `addable` rules (`AddRule`, `check_addable`) for who may add whom over HTTP, `cached`, `fail_open`, `accept_if`, `refresh_meta` for the `meta` snapshot on memberships, and the `RefreshParticipantMeta` job (`refresh_stale_meta`), which apps schedule themselves. `src/participants/missing.rs` is the read-only `chat:missing-participants` command; a resolver that wraps another must forward `resolve_uncached`, which the command asks through. `src/participants/clean_up.rs` is `chat:clean-up-participants`, which removes or anonymizes the same people, and `src/participants/anonymize.rs` replaces someone in every table.
- `src/details.rs`: `participant_details` (resolvers first) and the older `ParticipantDetails` hook, used for kinds without a resolver.
- `src/bots.rs`: the `Bot` trait, the `Bots` registry, the `ReplyAsBot` job and `ReplyStream` (streamed replies, published with `broadcasting::publish_now`).
- `build.rs` and `src/tables.rs`: table names and the database connection, for every query. `build.rs` reads `CHAT_TABLE_PREFIX` and `CHAT_DATABASE_CONNECTION`; `src/tables.rs` has `prefixed!`, `with_table!`, `table`, `transaction`, `connection`, `migrate` and `Sql`.
- `src/events.rs`: events dispatched after each change commits, and the channels each one broadcasts on.
- `src/broadcasting.rs`: channel names (including the `chat.presence.{id}.{version}` presence channel), subscription authorization, `dispatch`, which publishes straight to Reverb (the queue is for apps that name one for broadcasts, and for failures) and leaves out the requesting browser tab, `Turn`, which keeps messages in order, and `publish_now` for one-off broadcasts that skip the queue.
- `database/migrations/`: one file per table or change, dated (`2026_12_20_00000N`, then later dates for later changes). Never edit a migration that has shipped in a release, which every one in 0.1.0 has; add one.
- `tests/`: one file per feature, sharing `tests/common/mod.rs`. `tests/fuzz_*.rs` draw generated input from `tests/common/fuzz.rs` (`FUZZ_SEED`, `FUZZ_CASES`); `tests/load_broadcasting.rs` runs against a stand-in Reverb (`CHAT_LOAD_SCALE`), one port per test because the framework's HTTP client pools connections across test runtimes.

## Conventions

- Participants are `ParticipantRef { kind, id }` values, with `id` a `ParticipantId` (text); any app model implements `Messageable`, and participants needn't be rows in the app's database. Store ids with `.to_string()` / compare with `.as_str()`. Anything that adds people must go through `participants::check` first, outside the transaction. A route that adds people a client named must also run `participants::check_addable`.
- A new table or JSON column that says who someone is must be handled in `src/participants/anonymize.rs`, and added to its test.
- Build participant channel names with `broadcasting::participant_channel` (it encodes kind and id), never by hand.
- Never write a table or index name that starts with `chat_` in code. Use `prefixed!("messages")`, also in migrations, and `with_table!` for a `#[model]` (add a new table to `TABLES` in `build.rs`). Raw SQL on the package's tables goes through `Sql` in `src/tables.rs`, not `db::query!`: there the tables are written with their default names, and the prefix is swapped in.
- The chat tables can be on a connection of their own. Use `tables::table`, `tables::transaction` and `tables::connection` instead of the `db::` functions, which `clippy.toml` refuses, and wrap the body of each migration in `tables::migrate(tx, file!(), ..)`.
- Wrap text columns that hold ids, or anything else that must match exactly, in `tables::exact` in migrations. MySQL and MariaDB otherwise take `a`, `A` and `á` as equal, which would let one participant pass for another.
- Move `last_read_message_id` only through `Participant::advance_read`, which never moves it back. `Conversation::send` locks the conversation row before it inserts, so message ids commit in order; keep the lock first in that transaction.
- `chat_messages.flag_count` and `last_flag_id` mirror `chat_message_flags`. Change flags only through `Message::flag` and `Message::unflag`.
- Write several rows with `Participant::insert(..)` and the `row!` macro, not `create!` in a loop (`create_many` also runs one insert per row).
- Both `Conversation::send` and `Message::save_to_notes` save through `Conversation::deliver`, which checks nothing about the message. Attachments are owned by one message, which deletes the files when it is unsent, so copy files for another message, never share a path.
- Unsent messages stay as rows with `unsent_at` set and an empty body. Leave them out of anything counted as unread or shown to bots. Messages a moderator removed (`Message::remove`) also have `unsent_at`, plus `removed_at`, so the same filters cover them.
- Bodies may be encrypted at rest. Any code that loads messages with its own query must call `Message::decrypt` or `Message::decrypt_all` before reading `body`.
- Check `data` from callers with `ChatConfig::check_data_size` before storing it.
- A `Message` or `Conversation` the caller holds may be older than the database. Anything that decides from its state (unsent, removed, `last_message_id`) must read it again with a lock, inside the transaction that writes; see `Message::lock_sent`.
- Something a member does to a message (react, pin, flag) must check `Message::ensure_visible_to`, not only that they are a member.
- Drop NUL characters from text that is stored or searched (`crate::text::without_nul`); PostgreSQL refuses them.
- Unread counts stop at `MAX_UNREAD_COUNT` everywhere. `unread_counts` in `src/inbox.rs` explains why its query is written the way it is; time any change to it on Postgres with long backlogs. MySQL and MariaDB have a version of their own, `unread_counts_mysql`: they use an index range only for a bound given as a value, not one from an outer query.
- Every list that can grow has a limit and a way to the next page. Page by id where the order is the id, and by a cursor from `src/cursor.rs` where it isn't: rows move, so a cursor holds the sort values, not just an id.
- Queries that take the newest rows of one conversation bind their limit (`LIMIT {limit}` in `Sql`). The query builder writes it into the SQL, and PostgreSQL then reuses a plan that reads the whole conversation; see `Conversation::messages_as`. To check a query, set `plan_cache_mode = force_generic_plan`.
- `NotifyUnread` runs once for the whole group, then queues itself with `membership_ids` for each batch. Load what members share once per batch, not per member.
- The PostgreSQL search expression in `src/search.rs` and the index built by the latest search-index migration must match, or search stops using the index.
- On MySQL, a required word that its full-text index leaves out (shorter than three letters, or a stopword) matches nothing. `MySqlWords` in `src/search/mysql.rs` keeps those out of the index search.
- On MySQL and MariaDB, `match .. against` collects every match on the whole site before any other condition or limit counts, so never use it for a common word where something else will do. `contains_word` finds the same words by reading the messages. Keep the two in step: `words_match_the_same_in_new_and_old_messages` in `tests/search.rs` compares them.
- A `MessageSearchEngine` only suggests ids. Load them through the visibility conditions in `search_messages`, never straight from the engine's answer. `IndexMessages` holds ids, not text, and reads each message again after writing it; keep both. Code that changes whether or how a message can be found must queue it.
- Never mark `Message` as `searchable`: the framework would send every message to the app's `SEARCH_ENGINE`, including for apps that set it for other models. `LaravelSearch` uses a read-only model of its own.
- Return `ChatError` variants (each has an HTTP status) for expected failures.
- Every channel a conversation is broadcast on ends in its `channel_version`, which `Conversation::move_channels` raises when members leave or are anonymized, so they hear nothing more, and when they join, so nothing sent before reaches them (unless new members see history). Whatever starts or ends a membership must do so in the same transaction. An event gets the version from the transaction that made the change (`send`), or from `broadcasting::channel_version` right before it is dispatched, never from a `Conversation` loaded earlier.
- A live event reaches every member, also those who can't see older messages. Only an event about a new message may carry text; anything about an older one carries its id.
- A check that someone is a member or an admin counts only in the transaction that writes, with `Participant::lock_member`. Take locks in this order: the conversation, the message, the participant. Reads that authorize, such as `may_join`, get everything they compare in one query.
- Dispatch events after the transaction that made the change. Use `broadcasting::dispatch` for events that broadcast, and `broadcasting::dispatch_people` for those that list people and go to each one's channel.
- Reverb refuses requests over 10,000 bytes. An event that carries text or JSON of any length must shorten itself in `broadcast_with` when `broadcasting::fits` says no, and mark that with `truncated`.
- Anything that shows a message to someone who joined later (previews, downloads) must respect `cleared_through_message_id`; see `Conversation::can_see`.
- Keep the README in step with public API changes, including the "What changed" table, and the docs site in `docs/` too (guides, recipes, `reference/`). CI builds it with mdBook and checks its links. The rules for apps in `docs/src/getting-started/coding-agents.md` are pasted into other repositories, so correct them there when behavior changes.
