//! Where a page of a list starts, for lists that aren't ordered by id.

use crate::tables;
use std::fmt;
use std::str::FromStr;

use laravel::db::{Condition, Driver};
use laravel::time::Timestamp;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Conversation;

/// A place in the inbox, or in the list of public conversations: just after
/// one conversation. It remembers where that conversation stood, so the next
/// page goes on from the same place even if a new message has since moved the
/// conversation to the top.
///
/// Get one from [`InboxEntry::cursor`](crate::InboxEntry::cursor) or
/// [`Conversation::cursor`]. It is text in JSON and in a URL; treat that text
/// as opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversationCursor {
    /// Whether the conversation was among the inbox's pinned ones.
    pub(crate) pinned: bool,
    /// The conversation's latest activity, if it had any.
    pub(crate) last_message_at: Option<Timestamp>,
    /// The conversation's id.
    pub(crate) id: i64,
}

impl ConversationCursor {
    /// Conversations that come after this place, with the latest activity
    /// first and then the highest id.
    ///
    /// Those without messages are first on PostgreSQL and last elsewhere,
    /// which is how each database sorts null.
    pub(crate) fn rest(&self) -> laravel::Result<Condition> {
        let nulls_first = tables::connection()?.driver() == Driver::Postgres;
        let lower_id = Conversation::id.lt(self.id);

        Ok(match self.last_message_at {
            None => {
                let empty = Conversation::last_message_at.is_null() & lower_id;
                if nulls_first {
                    empty | Conversation::last_message_at.is_not_null()
                } else {
                    empty
                }
            }
            Some(at) => {
                let older = Conversation::last_message_at.lt(at)
                    | (Conversation::last_message_at.eq(at) & lower_id);
                if nulls_first {
                    older
                } else {
                    older | Conversation::last_message_at.is_null()
                }
            }
        })
    }
}

/// A cursor that doesn't have the form this package writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidCursor;

impl fmt::Display for InvalidCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a cursor from an earlier page")
    }
}

impl std::error::Error for InvalidCursor {}

impl fmt::Display for ConversationCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.", u8::from(self.pinned))?;
        match self.last_message_at {
            Some(at) => write!(f, "{}", at.as_microsecond())?,
            None => f.write_str("-")?,
        }
        write!(f, ".{}", self.id)
    }
}

impl FromStr for ConversationCursor {
    type Err = InvalidCursor;

    fn from_str(text: &str) -> Result<Self, InvalidCursor> {
        let mut parts = text.split('.');
        let (Some(pinned), Some(at), Some(id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(InvalidCursor);
        };

        Ok(Self {
            pinned: match pinned {
                "0" => false,
                "1" => true,
                _ => return Err(InvalidCursor),
            },
            last_message_at: match at {
                "-" => None,
                micros => Some(
                    micros
                        .parse()
                        .ok()
                        .and_then(|micros| Timestamp::from_microsecond(micros).ok())
                        .ok_or(InvalidCursor)?,
                ),
            },
            id: id.parse().map_err(|_| InvalidCursor)?,
        })
    }
}

/// A place in the moderation queue: just after one message. Get one from
/// [`FlaggedMessage::cursor`](crate::FlaggedMessage::cursor). It is text in
/// JSON and in a URL; treat that text as opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlaggedCursor {
    pub(crate) flag_count: i64,
    pub(crate) last_flag_id: i64,
}

impl fmt::Display for FlaggedCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.flag_count, self.last_flag_id)
    }
}

impl FromStr for FlaggedCursor {
    type Err = InvalidCursor;

    fn from_str(text: &str) -> Result<Self, InvalidCursor> {
        let (flag_count, last_flag_id) = text.split_once('.').ok_or(InvalidCursor)?;

        Ok(Self {
            flag_count: flag_count.parse().map_err(|_| InvalidCursor)?,
            last_flag_id: last_flag_id.parse().map_err(|_| InvalidCursor)?,
        })
    }
}

macro_rules! as_text {
    ($cursor:ty) => {
        impl Serialize for $cursor {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $cursor {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?
                    .parse()
                    .map_err(serde::de::Error::custom)
            }
        }
    };
}

as_text!(ConversationCursor);
as_text!(FlaggedCursor);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_survive_the_trip_through_text() {
        for cursor in [
            ConversationCursor {
                pinned: true,
                last_message_at: Some(Timestamp::from_microsecond(1_766_361_600_123_456).unwrap()),
                id: 42,
            },
            ConversationCursor {
                pinned: false,
                last_message_at: None,
                id: 7,
            },
        ] {
            assert_eq!(cursor.to_string().parse(), Ok(cursor));
        }

        let cursor = FlaggedCursor {
            flag_count: 5,
            last_flag_id: 1234,
        };
        assert_eq!(cursor.to_string().parse(), Ok(cursor));
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "42",
            "2.-.1",
            "0.x.1",
            "0.-.1.1",
            "0.99999999999999999999.1",
        ] {
            assert_eq!(text.parse::<ConversationCursor>(), Err(InvalidCursor));
        }
        for text in ["", "5", "5.x", "5.1.1"] {
            assert_eq!(text.parse::<FlaggedCursor>(), Err(InvalidCursor));
        }
    }
}
