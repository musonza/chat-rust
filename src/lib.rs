#![warn(missing_docs)]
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

pub mod attachments;
pub mod bots;
pub mod broadcasting;
mod config;
mod cursor;
mod details;
mod errors;
pub mod events;
pub mod http;
mod inbox;
pub mod models;
mod new_conversation;
pub mod notifications;
mod outgoing;
mod participant_ref;
pub mod participants;
pub mod presence;
mod search;
mod tables;
mod text;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

pub use attachments::NewAttachment;
pub use bots::{Bot, BotTurn, Bots, Incoming, RegistersBots, ReplyStream, TranscriptLine};
pub use config::{ChatConfig, MemberRemoval, Role};
pub use cursor::{ConversationCursor, FlaggedCursor, InvalidCursor};
pub use details::{
    DetailsFn, DetailsFuture, DetailsMap, NoDetails, ParticipantDetails, details_fn,
    participant_details,
};
pub use errors::ChatError;
pub use inbox::{InboxEntry, InboxOptions, MAX_UNREAD_COUNT, inbox, total_unread};
pub use models::{
    Attachment, Conversation, FlaggedMessage, Mention, Message, MessageDeletion, MessageFlag,
    MessagePin, Participant, Presence, Reaction, ReactionSummary, ReplyPreview, SavedFrom,
    mentions_of,
};
pub use models::{
    ConversationChanges, ConversationPage, FlaggedPage, MessagePage, ParticipantPage,
};
pub use new_conversation::NewConversation;
pub use notifications::{
    RegistersUnreadNotifier, UnreadMessages, UnreadNotifications, UnreadNotifier,
};
pub use outgoing::OutgoingMessage;
pub use participant_ref::{
    MAX_ID_CHARS, MAX_KIND_CHARS, Messageable, ParticipantId, ParticipantRef,
};
pub use participants::{
    AddRule, OnError, ParticipantKinds, ParticipantResolver, RefreshParticipantMeta,
    RegistersParticipantKinds, Resolved,
};
pub use presence::PresenceStatus;
#[cfg(feature = "laravel-search")]
pub use search::LaravelSearch;
pub use search::{
    EngineQuery, IndexAllMessages, IndexMessages, MessageDocument, MessageSearch,
    MessageSearchEngine, OnSearchError, RegistersMessageSearchEngine, SearchScope, search_messages,
};
pub use tables::{DATABASE_CONNECTION, TABLE_PREFIX};

laravel::db::migrations!(fn migrations = "database/migrations");

/// Adds the chat tables to the application's migrations and reads
/// [`ChatConfig`] from the environment.
pub struct ChatServiceProvider;

impl ServiceProvider for ChatServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    /// Adds the migrations, and binds [`NoDetails`] as the
    /// [`ParticipantDetails`] hook. The application replaces it by binding
    /// its own in `with_services`, which runs after providers. Also adds the
    /// `chat:missing-participants` and `chat:clean-up-participants` console
    /// commands.
    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.instance_as::<dyn ParticipantDetails>(std::sync::Arc::new(NoDetails));
        app.instance(broadcasting::Turns::default());
        // Bind the bot list even when the application registers no bots.
        app.builder::<Bots>();
        // Bind the participant kinds even when the application registers none.
        app.builder::<ParticipantKinds>();
        // Bind the search engine slot even when the application sets none.
        // These listen first, so a bot or notifier that fails can't keep a
        // message out of the engine.
        app.builder::<search::RegisteredEngine>();
        app.events()
            .listen(search::on_message_sent)
            .listen(search::on_message_edited)
            .listen(search::on_message_unsent)
            .listen(search::on_message_removed);
        app.events().listen(bots::on_message_sent);
        // Bind the notifier slot even when the application sets none.
        app.builder::<UnreadNotifications>();
        app.events().listen(notifications::on_message_sent);
        app.commands()
            .add::<participants::MissingParticipants>()
            .add::<participants::CleanUpParticipants>();
    }

    /// Refuses to start with an unknown `CHAT_MEMBER_REMOVAL` value, a
    /// `CHAT_TABLE_PREFIX` or `CHAT_DATABASE_CONNECTION` other than the one
    /// the app was built with, a connection the app doesn't define, a
    /// malformed `CHAT_SEARCH_LANGUAGE`, a message search engine whose
    /// settings can't work, or with `CHAT_ENCRYPT_MESSAGES` on and no usable
    /// `APP_KEY`.
    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let config = app.config().section::<ChatConfig>();
        config.removal()?;
        config.check_table_prefix()?;
        config.check_connection()?;
        config.search_language()?;
        search::check_engine(app).await?;

        if config.encrypt_messages {
            laravel::crypt::Encrypter::from_config(&app.config().app).map_err(|error| {
                laravel::abort_with(500, format!("CHAT_ENCRYPT_MESSAGES is on, but {error}."))
            })?;
        }

        Ok(())
    }
}
