/// A message about to be sent. A plain `&str` or `String` becomes a text
/// message; use the builder for other types or extra data.
#[derive(Clone, Debug)]
pub struct OutgoingMessage {
    pub kind: String,
    pub body: String,
    pub data: Option<serde_json::Value>,
}

impl OutgoingMessage {
    pub fn text(body: impl Into<String>) -> Self {
        Self {
            kind: "text".into(),
            body: body.into(),
            data: None,
        }
    }

    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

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
