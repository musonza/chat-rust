# Notes for coding agents

`musonza-chat` is a Laravel for Rust package: conversations, participants, messages, reactions, JSON routes and bots. It is a redesign of the PHP package musonza/chat, not a line-by-line port; the README's "What changed" table records the deliberate differences.

## Build and test

- Needs Rust 1.99 or newer (`laravel-rust` 0.4 requires it).
- Run `cargo test`. Tests use SQLite with `refresh_database`, each in its own transaction, and the `sync` queue, so queued work (such as bot replies) runs inline.
- `cargo build` on its own fails: the `database` feature of `laravel-rust` 0.4 needs a driver feature, which only the dev-dependency turns on.
- `laravel-rust` is a beta. Check its source in `~/.cargo/registry` rather than guessing at an API.

## Layout

- `src/models/`: `Conversation`, `Participant`, `Message`, `Reaction`.
- `src/http.rs`: routes that act as the logged-in user; non-members get 404.
- `src/bots.rs`: the `Bot` trait, the `Bots` registry and the `ReplyAsBot` job.
- `src/events.rs`: events dispatched after each change commits.
- `database/migrations/`: one file per table, dated `2026_12_20_00000N`.
- `tests/`: one file per feature, sharing `tests/common/mod.rs`.

## Conventions

- Participants are `ParticipantRef { kind, id }` values; any app model implements `Messageable`.
- Return `ChatError` variants (each has an HTTP status) for expected failures.
- Dispatch events after the transaction that made the change.
- Keep the README in step with public API changes, including the "What changed" table.
