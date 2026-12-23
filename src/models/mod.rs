//! The database models: conversations, their participants and messages,
//! and the reactions, per-participant deletions flags and attachments on messages.

pub(crate) mod attachment;
pub(crate) mod conversation;
mod mention;
mod message;
mod message_deletion;
mod message_flag;
mod message_pin;
mod participant;
mod presence;
mod reaction;

pub use attachment::Attachment;
pub use conversation::{
    Conversation, ConversationChanges, ConversationPage, MessagePage, ParticipantPage,
};
pub use mention::{Mention, mentions_of};
pub use message::{FlaggedMessage, FlaggedPage, Message, ReactionSummary, ReplyPreview, SavedFrom};
pub use message_deletion::MessageDeletion;
pub use message_flag::MessageFlag;
pub use message_pin::MessagePin;
pub use participant::Participant;
pub use presence::Presence;
pub use reaction::Reaction;
