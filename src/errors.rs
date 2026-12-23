use laravel::errors::Status;

/// Errors the chat package returns. Each carries its HTTP status, so a
/// handler can return it with `?` and the client gets a fitting response.
#[derive(Debug, thiserror::Error, Status)]
#[non_exhaustive]
pub enum ChatError {
    /// A new conversation was started with nobody in it. Status 422.
    #[error("A conversation needs at least one participant.")]
    #[status(422)]
    NoParticipants,

    /// A direct conversation was started with nobody to talk to, or with
    /// more than two participants. Status 422.
    #[error("A direct conversation is between two participants, or one and themselves.")]
    #[status(422)]
    InvalidDirectParticipants,

    /// A direct conversation between the same two participants already
    /// exists. Status 409. Use
    /// [`Conversation::find_or_start_direct`](crate::Conversation::find_or_start_direct)
    /// to get the existing one instead.
    #[error("A direct conversation between these participants already exists.")]
    #[status(409)]
    DirectConversationExists {
        /// The existing conversation.
        conversation_id: i64,
    },

    /// Someone tried to add or remove a participant in a direct conversation,
    /// whose members never change. Status 422.
    #[error("Participants can't be added to or removed from a direct conversation.")]
    #[status(422)]
    DirectConversationIsFixed,

    /// The given participant (in `kind:id` form) is not a member of the
    /// conversation. Status 403.
    #[error("`{0}` is not a participant in this conversation.")]
    #[status(403)]
    NotAParticipant(String),

    /// A reaction was empty or longer than 50 characters. Status 422.
    #[error("A reaction must be 1 to 50 characters.")]
    #[status(422)]
    InvalidReaction,

    /// The actor may not remove that member under the configured
    /// [`MemberRemoval`](crate::MemberRemoval) policy. Status 403.
    #[error("You can't remove other members from this conversation.")]
    #[status(403)]
    NotAllowedToRemove,

    /// The actor is not an admin, and only admins may add members. Status 403.
    #[error("Only admins can add members to this conversation.")]
    #[status(403)]
    NotAllowedToAdd,

    /// The logged-in user may not add this participant (in `kind:id` form):
    /// their kind's [`addable`](crate::ParticipantKinds::addable) rule leaves
    /// them out, or they are of another kind than the user and it has no rule.
    /// It doesn't say whether the participant exists. Status 403.
    #[error("You can't add `{0}` to a conversation.")]
    #[status(403)]
    NotAllowedToAddParticipant(String),

    /// The actor is not an admin, and only admins may change roles. Status 403.
    #[error("Only admins can change roles in this conversation.")]
    #[status(403)]
    NotAnAdmin,

    /// A message had neither a body nor an attachment. Status 422.
    #[error("A message needs a body or an attachment.")]
    #[status(422)]
    EmptyMessage,

    /// A participant tried to flag their own message. Status 422.
    #[error("You can't flag your own message.")]
    #[status(422)]
    CannotFlagOwnMessage,

    /// A flag reason was longer than 500 characters. Status 422.
    #[error("A flag reason can be at most 500 characters.")]
    #[status(422)]
    InvalidFlagReason,

    /// Someone other than the sender tried to edit or unsend a message.
    /// Status 403.
    #[error("Only the sender can change this message.")]
    #[status(403)]
    NotYourMessage,

    /// The message was unsent, so it can't be edited, replied to, reacted
    /// to, pinned or saved. Status 422.
    #[error("This message was unsent.")]
    #[status(422)]
    MessageUnsent,

    /// The message to save, react to, pin or flag doesn't exist, or the person
    /// can't see it: they deleted or cleared it, or joined later. Status 404.
    #[error("This message can't be found.")]
    #[status(404)]
    MessageNotFound,

    /// Someone tried to save a message to their notes from those notes.
    /// Status 422.
    #[error("This message is already in your notes.")]
    #[status(422)]
    AlreadyInNotes,

    /// The message is older than the configured edit window. Status 403.
    #[error("This message is too old to change.")]
    #[status(403)]
    EditWindowClosed,

    /// A member who is not an admin tried to rename a group or replace its data.
    #[error("Only admins can change this group's name and data.")]
    #[status(403)]
    NotAllowedToEditConversation,

    #[error("`data` can be at most {max_bytes} bytes as JSON.")]
    #[status(422)]
    /// A conversation's or message's `data` is larger than `CHAT_MAX_DATA_BYTES`.
    DataTooLarge {
        /// The configured limit, in bytes of JSON.
        max_bytes: u64,
    },

    /// A conversation's name was longer than 255 characters. Status 422.
    #[error("A conversation's name can be at most 255 characters.")]
    #[status(422)]
    NameTooLong,

    /// A message's type was longer than 255 characters. Status 422.
    #[error("A message's type can be at most 255 characters.")]
    #[status(422)]
    MessageTypeTooLong,

    /// A message search was given blank terms.
    #[error("Search terms can't be empty.")]
    #[status(422)]
    EmptySearch,

    /// The application's search engine failed, and it doesn't leave searches
    /// to the database then. Status 503.
    #[error("Search is unavailable right now.")]
    #[status(503)]
    SearchUnavailable,

    /// A reply named a message outside the conversation, one the sender
    /// can't see, or one that doesn't exist. Status 422.
    #[error("A reply must be to a message in the same conversation.")]
    #[status(422)]
    InvalidReplyTarget,

    /// A message had more files than [`MAX_ATTACHMENTS`](crate::attachments::MAX_ATTACHMENTS).
    /// Status 422.
    #[error("A message can carry at most {0} attachments.")]
    #[status(422)]
    TooManyAttachments(usize),

    /// A participant (in `kind:id` form) whose kind or id is empty, too
    /// long or holds control characters. Status 422.
    #[error("`{0}` is not a valid participant.")]
    #[status(422)]
    InvalidParticipant(String),

    /// A participant (in `kind:id` form) that the resolver for its kind
    /// doesn't find, or whose kind has no resolver while others do.
    /// Status 422.
    #[error("`{0}` doesn't exist.")]
    #[status(422)]
    UnknownParticipant(String),

    /// The resolver for this participant kind failed, and it refuses
    /// changes while it can't check. Status 503.
    #[error("Participants of kind `{0}` can't be checked right now.")]
    #[status(503)]
    ParticipantLookupFailed(String),

    /// A file was larger than `CHAT_ATTACHMENT_MAX_KB`, given here. Status 422.
    #[error("An attachment can be at most {0} KB.")]
    #[status(422)]
    AttachmentTooLarge(u64),
}
