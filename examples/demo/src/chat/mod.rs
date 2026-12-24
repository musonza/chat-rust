//! How the demo plugs musonza-chat in: names and colors for participants,
//! Ada, a bot that streams her replies, from Claude when there is an API
//! key, and unread notification emails filed for the mailbox page.

mod ada;
mod claude;
mod details;
mod notify;
mod push;
pub mod sample;
pub mod tools;

pub use ada::{Ada, Claude, ada};
pub use details::{addable_users, bots, users};
pub use notify::notify;
