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

mod errors;
pub mod http;
pub mod events;
mod inbox;
pub mod models;
mod new_conversation;
mod outgoing;
mod participant_ref;

use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

pub use errors::ChatError;
pub use inbox::{InboxEntry, InboxOptions, inbox, total_unread};
pub use models::MessagePage;
pub use models::{Conversation, Message, Participant, Reaction, ReactionSummary};
pub use new_conversation::NewConversation;
pub use outgoing::OutgoingMessage;
pub use participant_ref::{Messageable, ParticipantRef};

laravel::db::migrations!(fn migrations = "database/migrations");

/// Adds the chat tables to the application's migrations.
pub struct ChatServiceProvider;

impl ServiceProvider for ChatServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
    }
}
