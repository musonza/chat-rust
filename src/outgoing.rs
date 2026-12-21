use crate::{Messageable, NewAttachment, ParticipantRef};

/// A message about to be sent. A plain `&str` or `String` becomes a text
/// message; use the builder for other types, extra data, attachments or a
/// reply.
#[derive(Clone, Debug)]
pub struct OutgoingMessage {
    /// The message type, `text` unless set with [`OutgoingMessage::kind`].
    pub kind: String,
    /// The message text. It can't be empty or only whitespace.
    pub body: String,
    /// Free-form JSON stored with the message.
    pub data: Option<serde_json::Value>,
    /// Files to store and send with the message. With at least one, the
    /// body may be empty.
    pub attachments: Vec<NewAttachment>,
    /// The message this one replies to, which must be in the same
    /// conversation.
    pub reply_to_id: Option<i64>,
    /// Participants the message mentions. Only people in the conversation
    /// are stored; see [`mention`](Self::mention).
    pub mentions: Vec<ParticipantRef>,
}

impl OutgoingMessage {
    /// A text message with this body.
    pub fn text(body: impl Into<String>) -> Self {
        Self {
            kind: "text".into(),
            body: body.into(),
            data: None,
            attachments: Vec::new(),
            reply_to_id: None,
            mentions: Vec::new(),
        }
    }

    /// Sets the message type, such as `image` or `system`. The package treats
    /// every type the same; the application decides what each one means.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

    /// Attaches free-form JSON, such as an image URL or a link preview.
    pub fn data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }

    /// Adds a file. A message carries at most
    /// [`MAX_ATTACHMENTS`](crate::attachments::MAX_ATTACHMENTS).
    pub fn attach(mut self, attachment: NewAttachment) -> Self {
        self.attachments.push(attachment);
        self
    }

    /// Makes the message a reply to `message_id`.
    pub fn reply_to(mut self, message_id: i64) -> Self {
        self.reply_to_id = Some(message_id);
        self
    }

    /// Mentions a participant. The package doesn't read `@names` out of the
    /// body, since only the app knows its usernames: resolve them and pass
    /// who they are here. Mentions of people outside the conversation, and
    /// of the sender, are dropped.
    pub fn mention(mut self, who: &impl Messageable) -> Self {
        self.mentions.push(who.participant_ref());
        self
    }

    /// Mentions several participants; see [`mention`](Self::mention).
    pub fn mentions(mut self, people: impl IntoIterator<Item = ParticipantRef>) -> Self {
        self.mentions.extend(people);
        self
    }
}

impl From<&str> for OutgoingMessage {
    fn from(body: &str) -> Self {
        Self::text(body)
    }
}

impl From<String> for OutgoingMessage {
    fn from(body: String) -> Self {
        Self::text(body)
    }
}
