use std::fmt;

use serde::{Deserialize, Serialize};

/// The longest participant id, in characters. The `messageable_id` columns
/// hold this many.
pub const MAX_ID_CHARS: usize = 191;

/// The longest participant kind, in characters.
pub const MAX_KIND_CHARS: usize = 100;

/// A participant's id within its kind: an integer key, a UUID, or any
/// string, such as a Slack member id or a phone number. It is stored and
/// compared as text, so `ParticipantId::from(42)` and
/// `ParticipantId::from("42")` are the same id.
///
/// JSON always carries it as a string, so large integer keys reach
/// JavaScript intact. When reading JSON it accepts a number too.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ParticipantId(String);

impl ParticipantId {
    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Parses the id into the app's key type, such as `i64` or `Uuid`.
    pub fn parse<T: std::str::FromStr>(&self) -> Result<T, T::Err> {
        self.0.parse()
    }

    /// The id as text, taking ownership.
    pub fn into_string(self) -> String {
        self.0
    }

    /// Whether the id can be stored: not empty, at most [`MAX_ID_CHARS`]
    /// characters, and without control characters.
    pub fn is_valid(&self) -> bool {
        is_storable(&self.0, MAX_ID_CHARS)
    }
}

fn is_storable(value: &str, max_chars: usize) -> bool {
    !value.is_empty() && value.chars().count() <= max_chars && !value.chars().any(char::is_control)
}

impl fmt::Display for ParticipantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ParticipantId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for ParticipantId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for ParticipantId {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for ParticipantId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl From<String> for ParticipantId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&String> for ParticipantId {
    fn from(id: &String) -> Self {
        Self(id.clone())
    }
}

impl From<&str> for ParticipantId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

impl From<&ParticipantId> for ParticipantId {
    fn from(id: &ParticipantId) -> Self {
        id.clone()
    }
}

impl From<ParticipantId> for String {
    fn from(id: ParticipantId) -> Self {
        id.0
    }
}

macro_rules! from_integer {
    ($($int:ty),*) => {$(
        impl From<$int> for ParticipantId {
            fn from(id: $int) -> Self {
                Self(id.to_string())
            }
        }
    )*};
}

from_integer!(i32, i64, u32, u64, usize);

#[cfg(feature = "uuid")]
impl From<uuid::Uuid> for ParticipantId {
    fn from(id: uuid::Uuid) -> Self {
        Self(id.to_string())
    }
}

impl<'de> Deserialize<'de> for ParticipantId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Signed(i64),
            Unsigned(u64),
        }

        Ok(match Raw::deserialize(deserializer)? {
            Raw::Text(id) => Self(id),
            Raw::Signed(id) => id.into(),
            Raw::Unsigned(id) => id.into(),
        })
    }
}

/// Who takes part in a conversation, named by a short type name and an id:
/// `ParticipantRef::new("user", 42)` is user 42, and
/// `ParticipantRef::new("slack", "U024BE7LH")` is a Slack member.
///
/// This replaces Eloquent's polymorphic `messageable` relation with a plain
/// value. A participant can be any model of the app, with any key type, or
/// someone who lives outside the app's database altogether. Register a
/// resolver per kind with
/// [`app.chat_participants()`](crate::RegistersParticipantKinds::chat_participants)
/// to say which ids exist and who they are.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ParticipantRef {
    /// A short name for the participant's type, such as `user` or `bot`.
    pub kind: String,
    /// The participant's id within its kind, such as the model's primary key.
    pub id: ParticipantId,
}

impl ParticipantRef {
    /// The participant of type `kind` with id `id`.
    pub fn new(kind: impl Into<String>, id: impl Into<ParticipantId>) -> Self {
        Self {
            kind: kind.into(),
            id: id.into(),
        }
    }

    /// A stable string form, such as `user:42`. A `%`, `:` or `|` inside
    /// the kind or id is written as `%25`, `%3A` or `%7C`, so two different
    /// participants never share a key.
    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            escape_key(&self.kind),
            escape_key(self.id.as_str())
        )
    }

    /// Whether the kind and id can be stored: neither empty nor holding
    /// control characters, the kind at most [`MAX_KIND_CHARS`] characters and
    /// the id at most [`MAX_ID_CHARS`].
    pub fn is_valid(&self) -> bool {
        is_storable(&self.kind, MAX_KIND_CHARS) && self.id.is_valid()
    }
}

fn escape_key(part: &str) -> std::borrow::Cow<'_, str> {
    if !part.contains(['%', ':', '|']) {
        return part.into();
    }

    part.replace('%', "%25")
        .replace(':', "%3A")
        .replace('|', "%7C")
        .into()
}

impl fmt::Display for ParticipantRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_and_text_ids_are_the_same_id() {
        assert_eq!(ParticipantId::from(42), ParticipantId::from("42"));
        assert_eq!(ParticipantRef::new("user", 42).key(), "user:42");
    }

    #[test]
    fn keys_never_collide() {
        let a = ParticipantRef::new("a", "b:c");
        let b = ParticipantRef::new("a:b", "c");
        assert_ne!(a.key(), b.key());
        assert_eq!(a.key(), "a:b%3Ac");
    }

    #[test]
    fn ids_read_from_numbers_or_strings_and_write_as_strings() {
        let id: ParticipantId = serde_json::from_str("42").unwrap();
        assert_eq!(id, "42");
        let id: ParticipantId = serde_json::from_str("\"c_81f2\"").unwrap();
        assert_eq!(id, "c_81f2");
        assert_eq!(
            serde_json::to_string(&ParticipantId::from(7)).unwrap(),
            "\"7\""
        );
    }

    #[test]
    fn validity() {
        assert!(ParticipantRef::new("user", 1).is_valid());
        assert!(!ParticipantRef::new("user", "").is_valid());
        assert!(!ParticipantRef::new("", 1).is_valid());
        assert!(!ParticipantRef::new("user", "a\nb").is_valid());
        assert!(!ParticipantRef::new("user", "x".repeat(MAX_ID_CHARS + 1)).is_valid());
    }
}
