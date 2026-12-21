# Installation

You need a Laravel for Rust app (`laravel-rust` 0.4) and Rust 1.99 or newer. If you don't have an app yet, start one from the Laravel for Rust skeleton first.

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

## Run the migrations

```shell
laravel migrate
```

This creates `chat_conversations`, `chat_participants`, `chat_messages`, `chat_reactions`, `chat_message_deletions`, `chat_message_flags`, `chat_attachments`, `chat_message_pins` and `chat_mentions`.

## Make your users participants

The package knows participants only as a kind and an id, so any model can take part in conversations: users, teams, bots. Implement `Messageable` on each one:

```rust
use musonza_chat::{Messageable, ParticipantRef};

impl Messageable for User {
    fn participant_ref(&self) -> ParticipantRef {
        ParticipantRef::new("user", self.id as i64)
    }
}
```

Pick one `kind` string per model and never change it: it is stored on every participant and message row. A `ParticipantRef` also works on its own wherever a participant is expected, so you don't need to load a model to talk about someone.

Next: [Your first conversation](first-conversation.md).
