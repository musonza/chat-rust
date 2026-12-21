//! The database models: conversations, their participants and messages,
//! and the reactions, per-participant deletions flags and attachments on messages.

pub(crate) mod attachment;
mod conversation;
mod message;
mod message_deletion;
mod message_flag;
mod participant;
mod reaction;

pub use attachment::Attachment;
pub use conversation::{Conversation, ConversationChanges, MessagePage};
pub use message::{FlaggedMessage, Message, ReactionSummary, ReplyPreview};
pub use message_deletion::MessageDeletion;
pub use message_flag::MessageFlag;
pub use participant::Participant;
pub use reaction::Reaction;
