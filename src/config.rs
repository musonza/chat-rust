use laravel::config::Section;
use laravel::prelude::Enum;
use serde::{Deserialize, Serialize};

/// The package's settings, read from the environment.
#[derive(Clone, Debug, Section)]
pub struct ChatConfig {
    /// Who may remove someone else from a group: `leave_only` (nobody;
    /// members can only leave), `admins`, or `any_member`.
    #[env("CHAT_MEMBER_REMOVAL", default = "leave_only")]
    pub member_removal: String,

    /// Encrypt message bodies at rest with the application's `APP_KEY`.
    /// Messages stored before this was turned on stay readable.
    #[env("CHAT_ENCRYPT_MESSAGES", default = false)]
    pub encrypt_messages: bool,
    /// Whether chat events go out over the app's broadcast connection.
    /// The connection itself is `BROADCAST_CONNECTION`, which defaults to
    /// `discard`, so nothing is sent until the app sets up Reverb.
    #[env("CHAT_BROADCAST", default = true)]
    pub broadcast: bool,
}

impl ChatConfig {
    pub fn removal(&self) -> laravel::Result<MemberRemoval> {
        MemberRemoval::parse(&self.member_removal)
    }
}

/// Who may remove another member from a group conversation. Anyone may
/// always remove themselves, which is leaving.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MemberRemoval {
    /// Members can only leave. The default.
    #[default]
    LeaveOnly,
    /// Admins can remove members.
    Admins,
    /// Any member can remove any other, as in the PHP package.
    AnyMember,
}

impl MemberRemoval {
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
pub enum Role {
    Member,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Member => "member",
            Role::Admin => "admin",
        }
    }
}
