use laravel::config::Section;
use laravel::prelude::Enum;
use serde::{Deserialize, Serialize};

/// The package's settings, read from the environment.
#[derive(Clone, Debug, Section)]
pub struct ChatConfig {
    /// Who may remove someone else from a group: `leave_only` (nobody;
    /// members can only leave), `admins`, or `any_member`. With `admins`,
    /// only admins may add people too, so a removed member can't be
    /// added straight back by a friend.
    #[env("CHAT_MEMBER_REMOVAL", default = "leave_only")]
    pub member_removal: String,

    /// Whether people added to a group see the messages sent before they
    /// joined. Off by default: new members start at the moment they join,
    /// and someone removed and added back doesn't see what was said while
    /// they were out.
    #[env("CHAT_NEW_MEMBERS_SEE_HISTORY", default = false)]
    pub new_members_see_history: bool,

    /// Encrypt message bodies at rest with the application's `APP_KEY`.
    /// Messages stored before this was turned on stay readable.
    #[env("CHAT_ENCRYPT_MESSAGES", default = false)]
    pub encrypt_messages: bool,

    /// Whether chat events go out over the app's broadcast connection.
    /// The connection itself is `BROADCAST_CONNECTION`, which defaults to
    /// `discard`, so nothing is sent until the app sets up Reverb.
    #[env("CHAT_BROADCAST", default = true)]
    pub broadcast: bool,

    /// How many minutes after sending a sender may still edit or unsend a
    /// message. `0`, the default, means no limit.
    #[env("CHAT_EDIT_WINDOW_MINUTES", default = 0)]
    pub edit_window_minutes: u64,

    /// The most bytes the `data` of a conversation or message may take, as
    /// JSON. Larger values are refused with [`ChatError::DataTooLarge`](crate::ChatError::DataTooLarge).
    /// `0` means no limit. The default is 16 KiB.
    #[env("CHAT_MAX_DATA_BYTES", default = 16384)]
    pub max_data_bytes: u64,

    /// The PostgreSQL text search configuration that message search uses,
    /// such as `english`, `simple` (no stemming, for any language) or
    /// `german`. The full-text index is built with the value set when the
    /// migration runs; after changing it, rebuild the index (see the README).
    /// MySQL and SQLite ignore it.
    #[env("CHAT_SEARCH_LANGUAGE", default = "english")]
    pub search_language: String,

    /// The storage disk for message attachments. Empty, the default, means
    /// the app's default disk (`FILESYSTEM_DISK`). Keep it a private disk:
    /// files are reached through signed links.
    #[env("CHAT_ATTACHMENTS_DISK", default = "")]
    pub attachments_disk: String,

    /// The largest attachment, in kilobytes. `0` means no limit of the
    /// package's own; the app's upload limit still applies.
    #[env("CHAT_ATTACHMENT_MAX_KB", default = 10240)]
    pub attachment_max_kb: u64,

    /// How many minutes a signed attachment link works.
    #[env("CHAT_ATTACHMENT_URL_MINUTES", default = 30)]
    pub attachment_url_minutes: u64,
}

impl ChatConfig {
    /// The parsed [`member_removal`](Self::member_removal) rule.
    pub fn removal(&self) -> laravel::Result<MemberRemoval> {
        MemberRemoval::parse(&self.member_removal)
    }

    /// The checked [`search_language`](Self::search_language): letters,
    /// digits and `_` only, as PostgreSQL configuration names are.
    pub fn search_language(&self) -> laravel::Result<&str> {
        let language = self.search_language.trim();
        let valid = !language.is_empty()
            && language
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');

        if !valid {
            return Err(laravel::abort_with(
                500,
                format!(
                    "CHAT_SEARCH_LANGUAGE must be a PostgreSQL text search configuration such as `english` or `simple`, not `{language}`."
                ),
            ));
        }

        Ok(language)
    }

    /// Refuses `data` larger than [`max_data_bytes`](Self::max_data_bytes).
    pub fn check_data_size(&self, data: Option<&serde_json::Value>) -> laravel::Result<()> {
        let (Some(data), max) = (data, self.max_data_bytes) else {
            return Ok(());
        };

        if max > 0 {
            let size = serde_json::to_vec(data)
                .map(|bytes| bytes.len())
                .unwrap_or(usize::MAX);

            if size as u64 > max {
                return Err(crate::ChatError::DataTooLarge { max_bytes: max }.into());
            }
        }

        Ok(())
    }
}

/// Who may remove another member from a group conversation. Anyone may
/// always remove themselves, which is leaving.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum MemberRemoval {
    /// Members can only leave. The default.
    #[default]
    LeaveOnly,
    /// Admins can remove members, and only admins can add them.
    Admins,
    /// Any member can remove any other, as in the PHP package.
    AnyMember,
}

impl MemberRemoval {
    /// Reads a `CHAT_MEMBER_REMOVAL` value. An empty value is `leave_only`.
    pub fn parse(value: &str) -> laravel::Result<Self> {
        match value.trim() {
            "" | "leave_only" => Ok(Self::LeaveOnly),
            "admins" => Ok(Self::Admins),
            "any_member" => Ok(Self::AnyMember),
            other => Err(laravel::abort_with(
                500,
                format!(
                    "CHAT_MEMBER_REMOVAL must be leave_only, admins or any_member, not `{other}`."
                ),
            )),
        }
    }
}

/// A participant's role in a group conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Role {
    /// An ordinary member.
    Member,
    /// May change roles and rename the group or replace its data, and
    /// remove or add members when `CHAT_MEMBER_REMOVAL=admins`.
    Admin,
}

impl Role {
    /// The value stored in `chat_participants.role`.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Member => "member",
            Role::Admin => "admin",
        }
    }
}
