use serde::{Deserialize, Serialize};

/// Who takes part in a conversation: any model of the application, named by
/// a short type name and its key. `ParticipantRef::new("user", 42)` is user 42.
///
/// This replaces Eloquent's polymorphic `messageable` relation with a plain
/// value, so a participant can be any model and no extra query is needed to
/// know who someone is.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ParticipantRef {
    /// A short name for the model type, such as `user` or `bot`.
    pub kind: String,
    /// The model's primary key.
    pub id: i64,
}

impl ParticipantRef {
    /// The participant of type `kind` with key `id`.
    pub fn new(kind: impl Into<String>, id: i64) -> Self {
        Self {
            kind: kind.into(),
            id,
        }
    }

    /// A stable string form, such as `user:42`.
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }
}

impl std::fmt::Display for ParticipantRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.kind, self.id)
    }
}

/// Implemented by the application's models that can chat, usually `User`:
///
/// ```ignore
/// impl musonza_chat::Messageable for User {
///     fn participant_ref(&self) -> ParticipantRef {
///         ParticipantRef::new("user", self.id)
///     }
/// }
/// ```
pub trait Messageable {
    /// Who this model is in conversations.
    fn participant_ref(&self) -> ParticipantRef;
}

impl Messageable for ParticipantRef {
    fn participant_ref(&self) -> ParticipantRef {
        self.clone()
    }
}

impl<T: Messageable + ?Sized> Messageable for &T {
    fn participant_ref(&self) -> ParticipantRef {
        (**self).participant_ref()
    }
}
