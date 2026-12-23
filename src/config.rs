use laravel::config::Section;
use laravel::prelude::Enum;
use serde::{Deserialize, Serialize};

/// The package's settings, read from the environment.
#[derive(Clone, Debug, Section)]
pub struct ChatConfig {
    /// What the package's table names start with. The names are compiled
    /// in, so this only works where Cargo sees it, such as `[env]` in
    /// `.cargo/config.toml`; see [`TABLE_PREFIX`](crate::TABLE_PREFIX) for
    /// the one in use. When the running app has it set as well, it must be
    /// the same one. Empty, the default, means `chat_`.
    #[env("CHAT_TABLE_PREFIX", default = "")]
    pub table_prefix: String,

    /// The name of the database connection the package's tables are on. It
    /// is compiled in, as [`table_prefix`](Self::table_prefix) is; see
    /// [`DATABASE_CONNECTION`](crate::DATABASE_CONNECTION) for the one in
    /// use. Empty, the default, means the app's default connection.
    #[env("CHAT_DATABASE_CONNECTION", default = "")]
    pub database_connection: String,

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

    /// The largest request, in bytes, that chat events send to the broadcast
    /// connection. Reverb and other Pusher-protocol servers refuse larger
    /// ones, so a longer message goes out shortened, marked `truncated`, and
    /// a long list of members in several events. The default, 10000, is
    /// Reverb's own (`REVERB_MAX_REQUEST_SIZE`). `0` means no limit.
    #[env("CHAT_BROADCAST_MAX_BYTES", default = 10000)]
    pub broadcast_max_bytes: u64,

    /// How many minutes after sending a sender may still edit or unsend a
    /// message. `0`, the default, means no limit.
    #[env("CHAT_EDIT_WINDOW_MINUTES", default = 0)]
    pub edit_window_minutes: u64,

    /// The most bytes the `data` of a conversation or message may take, as
    /// JSON. Larger values are refused with [`ChatError::DataTooLarge`](crate::ChatError::DataTooLarge).
    /// `0` means no limit. The default is 16 KiB.
    #[env("CHAT_MAX_DATA_BYTES", default = 16384)]
    pub max_data_bytes: u64,

    /// Whether each membership keeps a snapshot of who the participant is
    /// ([`Participant::meta`](crate::Participant::meta)), from the
    /// resolver for their kind, so lists of members show names without a
    /// lookup. On by default.
    #[env("CHAT_PARTICIPANT_META", default = true)]
    pub participant_meta: bool,

    /// The PostgreSQL text search configuration that message search uses,
    /// such as `english`, `simple` (no stemming, for any language) or
    /// `german`. The full-text index is built with the value set when the
    /// migration runs; after changing it, rebuild the index (see the search guide).
    /// MySQL and SQLite ignore it.
    #[env("CHAT_SEARCH_LANGUAGE", default = "english")]
    pub search_language: String,

    /// Whether searches use the app's
    /// [`MessageSearchEngine`](crate::MessageSearchEngine), when it has
    /// registered one. Turn it off while
    /// [`IndexAllMessages`](crate::IndexAllMessages) fills a new engine, or
    /// to go back to searching the database: the engine is still kept up to
    /// date. On by default.
    #[env("CHAT_SEARCH_WITH_ENGINE", default = true)]
    pub search_with_engine: bool,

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

    /// How many minutes a message must sit unread before its recipients
    /// are notified, when the app has registered an
    /// [`UnreadNotifier`](crate::UnreadNotifier). `0` notifies as soon as a
    /// queue worker picks the job up.
    #[env("CHAT_NOTIFY_AFTER_MINUTES", default = 10)]
    pub notify_after_minutes: u64,

    /// Whether unread notifications quote the messages. Turn this off to
    /// keep message text out of email, SMS and Slack, for example when
    /// bodies are encrypted at rest.
    #[env("CHAT_NOTIFY_PREVIEWS", default = true)]
    pub notify_previews: bool,

    /// A link to a conversation in the app, put in unread notifications,
    /// with `{conversation}` standing for its id, such as
    /// `https://example.com/chat/{conversation}`. Empty leaves links out.
    #[env("CHAT_CONVERSATION_URL", default = "")]
    pub conversation_url: String,

    /// How many seconds someone counts as online after a heartbeat. Clients
    /// send one at about half this interval; see [`crate::presence`]. A
    /// tab that closes without saying so shows as offline once it passes.
    #[env("CHAT_ONLINE_SECONDS", default = 60)]
    pub online_seconds: u64,
}

impl ChatConfig {
    /// The parsed [`member_removal`](Self::member_removal) rule.
    pub fn removal(&self) -> laravel::Result<MemberRemoval> {
        MemberRemoval::parse(&self.member_removal)
    }

    /// Refuses a [`table_prefix`](Self::table_prefix) that isn't the one
    /// the app was built with, which would otherwise be ignored silently.
    pub(crate) fn check_table_prefix(&self) -> laravel::Result<()> {
        let built = crate::TABLE_PREFIX;

        match self.table_prefix.trim() {
            "" => Ok(()),
            set if set == built => Ok(()),
            set => Err(laravel::abort_with(
                500,
                format!(
                    "CHAT_TABLE_PREFIX is `{set}`, but the app was built with `{built}`. Table names are compiled in: set CHAT_TABLE_PREFIX where Cargo sees it, such as `[env]` in .cargo/config.toml, and build again."
                ),
            )),
        }
    }

    /// Refuses a [`database_connection`](Self::database_connection) that
    /// isn't the one the app was built with, and one the app doesn't define.
    pub(crate) fn check_connection(&self) -> laravel::Result<()> {
        let built = crate::DATABASE_CONNECTION;
        let set = self.database_connection.trim();

        if !set.is_empty() && Some(set) != built {
            let built = built.map_or("without one".to_owned(), |name| format!("with `{name}`"));
            return Err(laravel::abort_with(
                500,
                format!(
                    "CHAT_DATABASE_CONNECTION is `{set}`, but the app was built {built}. The connection is compiled in: set CHAT_DATABASE_CONNECTION where Cargo sees it, such as `[env]` in .cargo/config.toml, and build again."
                ),
            ));
        }

        if let Some(name) = built
            && let Err(error) = crate::tables::connection()
        {
            return Err(laravel::abort_with(
                500,
                format!(
                    "The chat tables are on the database connection `{name}` (CHAT_DATABASE_CONNECTION), which can't be used: {error}. Add it to the app's database configuration."
                ),
            ));
        }

        Ok(())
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
