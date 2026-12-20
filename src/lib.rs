//! Conversations, participants and messages for Laravel for Rust apps.
//!
//! A Rust take on [musonza/chat](https://github.com/musonza/chat). Register
//! [`ChatServiceProvider`] in `src/app.rs`, run `laravel migrate`, then:
//!
//! ```ignore
//! let mut conversation = NewConversation::direct(&alice, &bob).start().await?;
//! conversation.send(&alice, "Hello!").await?;
//! let unread = conversation.unread_count(&bob).await?;
//! let inbox = musonza_chat::inbox(&bob, InboxOptions::default()).await?;
//! ```

pub mod bots;
pub mod broadcasting;
mod config;
mod errors;
pub mod events;
pub mod http;
mod inbox;
pub mod models;
mod new_conversation;
mod outgoing;
mod participant_ref;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

pub use bots::{Bot, BotTurn, Bots, Incoming, RegistersBots, TranscriptLine};
pub use config::{ChatConfig, MemberRemoval, Role};
pub use errors::ChatError;
pub use inbox::{InboxEntry, InboxOptions, inbox, total_unread};
pub use models::MessagePage;
pub use models::{
    Conversation, FlaggedMessage, Message, MessageDeletion, MessageFlag, Participant, Reaction,
    ReactionSummary,
};
pub use new_conversation::NewConversation;
pub use outgoing::OutgoingMessage;
pub use participant_ref::{Messageable, ParticipantRef};

laravel::db::migrations!(fn migrations = "database/migrations");

/// Adds the chat tables to the application's migrations and reads
/// [`ChatConfig`] from the environment.
pub struct ChatServiceProvider;

impl ServiceProvider for ChatServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        // Bind the bot list even when the application registers no bots.
        app.builder::<Bots>();
        app.events().listen(bots::on_message_sent);
    }

    /// Refuses to start with an unknown `CHAT_MEMBER_REMOVAL` value.
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.config().section::<ChatConfig>().removal()?;

        Ok(())
    }
}
