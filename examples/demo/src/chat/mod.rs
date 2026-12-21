//! How the demo plugs musonza-chat in: names and colors for participants,
//! and Ada, a bot that streams her replies, from Claude when there is an
//! API key.

mod ada;
mod claude;
mod details;

pub use ada::{Ada, Claude, ada};
pub use details::details;
