/// A message about to be sent. A plain `&str` or `String` becomes a text
/// message; use the builder for other types or extra data.
#[derive(Clone, Debug)]
pub struct OutgoingMessage {
    /// The message type, `text` unless set with [`OutgoingMessage::kind`].
    pub kind: String,
    /// The message text. It can't be empty or only whitespace.
    pub body: String,
    /// Free-form JSON stored with the message.
    pub data: Option<serde_json::Value>,
}

impl OutgoingMessage {
    /// A text message with this body.
    pub fn text(body: impl Into<String>) -> Self {
        Self {
            kind: "text".into(),
            body: body.into(),
            data: None,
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
