# Installation

You need a Laravel for Rust app (`laravel-rust` 0.5) and Rust 1.99 or newer. If you don't have an app yet, start one from the Laravel for Rust skeleton first.

## Add the crate

```shell
cargo add musonza-chat --features postgres   # or sqlite, or mysql
```

The feature turns on the matching `laravel-rust` database driver. If your app already enables that driver on `laravel-rust` itself, you can leave the feature out.

> Until the first release is on crates.io, depend on the repository instead:
>
> ```toml
> musonza-chat = { git = "https://github.com/musonza/chat-rust", features = ["postgres"] }
> ```

## Register the service provider

```rust
// src/app.rs
use musonza_chat::ChatServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(ChatServiceProvider);
        })
        // ...
}
```

The provider adds the package's migrations to your app, reads its settings from the environment (see [Configuration](../reference/configuration.md)), and checks them when the app boots: an unknown `CHAT_MEMBER_REMOVAL` value, or `CHAT_ENCRYPT_MESSAGES=true` without a usable `APP_KEY`, stops the app from starting.

## Choose a table prefix (optional)

The package's tables start with `chat_`, such as `chat_messages`. If your app already has tables with those names, or you prefer another prefix, set `CHAT_TABLE_PREFIX` before you first run the migrations:

```toml
# .cargo/config.toml
[env]
CHAT_TABLE_PREFIX = "support_chat_"
```

The tables are then `support_chat_messages` and so on, and their indexes follow. The framework needs table names when the app compiles, so:

- Set the prefix where Cargo sees it: in `.cargo/config.toml` as above, or in the environment of the command that builds the app. Putting it only in `.env` isn't enough, and the app then refuses to start, with a message that says so.
- Use the same prefix for every build of the app. If you build in Docker, copy `.cargo/config.toml` into the image before the build.
- Changing it later doesn't rename anything. Rename the tables and indexes in a migration of your own, together with the new prefix.

The prefix can have up to 24 lowercase letters, digits and `_`, and can't start with a digit. In SQL of your own, use `musonza_chat::TABLE_PREFIX`. These docs use the default names.

## Use a separate database (optional)

The package uses the app's default database connection, which suits most apps. To keep the chat tables in another database, add a connection for it:

```rust
// src/config/database.rs
use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);

    if let Some(url) = env.get::<String>("CHAT_DATABASE_URL") {
        database.add_connection("chat", ConnectionConfig::new(url));
    }

    database
}
```

Then name it, before you first run the migrations:

```toml
# .cargo/config.toml
[env]
CHAT_DATABASE_CONNECTION = "chat"
```

Like the table prefix, the name is compiled in, so set it where Cargo sees it and use the same one for every build. The URL is read when the app starts, so each environment can have its own. The app refuses to start if it doesn't define the connection.

The chat database has to exist; `laravel migrate` then creates the chat tables there along with your app's own. The chat database keeps its own record of the package's migrations, in `chat_migrations`. So `migrate:fresh`, which empties only the app's database, leaves the chat tables and messages alone.

Know what you give up:

- **No shared transaction.** If your code sends a message inside a transaction on the app's database and that is rolled back, the message stays, but its broadcasts, bot replies and notifications don't go out. Send messages after the transaction commits.
- **No joins** between your tables and the chat tables in SQL.
- **Changing it later doesn't move anything.** Copy the tables yourself.

In tests with `refresh_database`, either keep both databases in memory (`sqlite::memory:`), or run the migrations once on the test databases first. `refresh_database` prepares only the app's own database, and rolls back what a test does in the others.

In code of your own, `musonza_chat::DATABASE_CONNECTION` is the name in use, if any.

## Run the migrations

```shell
laravel migrate
```

This creates `chat_conversations`, `chat_participants`, `chat_messages`, `chat_reactions`, `chat_message_deletions`, `chat_message_flags`, `chat_attachments`, `chat_message_pins`, `chat_mentions` and `chat_presences`.

## Make your users participants

The package knows participants only as a kind and an id, so any model can take part in conversations: users, teams, bots. Implement `Messageable` on each one:

```rust
use musonza_chat::{Messageable, ParticipantRef};

impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id)
    }
}
```

Pick one `kind` string per model and never change it: it is stored on every participant and message row. A `ParticipantRef` also works on its own wherever a participant is expected, so you don't need to load a model to talk about someone.

Next: [Your first conversation](first-conversation.md).
