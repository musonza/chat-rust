# Contributing

Bug reports, ideas and pull requests are welcome. For a larger change, open an issue first so we can agree on the approach. Report security problems privately, as [SECURITY.md](SECURITY.md) describes.

You need Rust 1.99 or newer. [AGENTS.md](AGENTS.md) describes how the code is laid out and the conventions it follows, for people as well as coding agents. The docs site has [its own notes](docs/README.md).

## Before you open a pull request

```shell
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

Record changes that users will notice in [CHANGELOG.md](CHANGELOG.md) under Unreleased, and update the pages in `docs/` that they affect.

To build the crate on its own, pick a driver: `cargo build --features sqlite`. `laravel-rust`'s `database` feature doesn't compile without one.

## Other databases

Each test runs against its own in-memory SQLite database. To run them on Postgres instead, point `TEST_DATABASE_URL` at a database the tests may create copies of:

```shell
TEST_DATABASE_URL=postgres://postgres:postgres@127.0.0.1/chat_test cargo test
```

A `mysql://` or `mariadb://` URL works too, with a user who may create and drop databases. Each test then empties a numbered copy, such as `chat_test_1`, and commits what it writes, because MySQL's full-text search only finds committed messages.

## Fuzz and load tests

The suite includes fuzz tests for search and attachments (`tests/fuzz_*.rs`) and broadcasting load tests (`tests/load_broadcasting.rs`, against a stand-in Reverb). Both run small by default. For a longer run, set `FUZZ_CASES` and `FUZZ_SEED` (a failing case prints its seed), and `CHAT_LOAD_SCALE`; `--nocapture` shows the load timings:

```shell
FUZZ_CASES=5000 FUZZ_SEED=42 cargo test --test fuzz_search --test fuzz_attachments
CHAT_LOAD_SCALE=10 cargo test --test load_broadcasting -- --nocapture
```

## What CI runs

On each push, CI runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the tests on SQLite. Once a pull request has the `full tests` label, it also runs the tests on Postgres, MySQL and MariaDB, checks that the crate builds on Rust 1.99, packages it with `cargo publish --dry-run --features sqlite`, and tests the demo. Every Monday it runs all of that on `main`, plus the fuzz tests with a fresh seed and the load tests at ten times their size.
