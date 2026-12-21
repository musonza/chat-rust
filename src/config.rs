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
}

impl ChatConfig {
    /// The parsed [`member_removal`](Self::member_removal) rule.
    pub fn removal(&self) -> laravel::Result<MemberRemoval> {
        MemberRemoval::parse(&self.member_removal)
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
    /// May change roles, and remove or add members when
    /// `CHAT_MEMBER_REMOVAL=admins`.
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
