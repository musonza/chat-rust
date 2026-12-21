use laravel::errors::Status;

/// Errors the chat package returns. Each carries its HTTP status, so a
/// handler can return it with `?` and the client gets a fitting response.
#[derive(Debug, thiserror::Error, Status)]
#[non_exhaustive]
pub enum ChatError {
    #[error("A conversation needs at least one participant.")]
    #[status(422)]
    NoParticipants,

    #[error("A direct conversation needs exactly two different participants.")]
    #[status(422)]
    InvalidDirectParticipants,

    #[error("A direct conversation between these participants already exists.")]
    #[status(409)]
    DirectConversationExists { conversation_id: i64 },

    #[error("Participants can't be added to or removed from a direct conversation.")]
    #[status(422)]
    DirectConversationIsFixed,

    #[error("`{0}` is not a participant in this conversation.")]
    #[status(403)]
    NotAParticipant(String),

    #[error("A reaction must be 1 to 50 characters.")]
    #[status(422)]
    InvalidReaction,

    #[error("You can't remove other members from this conversation.")]
    #[status(403)]
    NotAllowedToRemove,

    #[error("Only admins can add members to this conversation.")]
    #[status(403)]
    NotAllowedToAdd,

    #[error("Only admins can change roles in this conversation.")]
    #[status(403)]
    NotAnAdmin,

    #[error("A message body can't be empty.")]
    #[status(422)]
    EmptyMessage,

    #[error("You can't flag your own message.")]
    #[status(422)]
    CannotFlagOwnMessage,

    #[error("A flag reason can be at most 500 characters.")]
    #[status(422)]
    InvalidFlagReason,

    #[error("Only the sender can change this message.")]
    #[status(403)]
    NotYourMessage,

    #[error("This message was unsent.")]
    #[status(422)]
    MessageUnsent,

    #[error("This message is too old to change.")]
    #[status(403)]
    EditWindowClosed,
}
