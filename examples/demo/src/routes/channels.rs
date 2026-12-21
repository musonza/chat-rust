use laravel::broadcast::Channels;

use crate::models::User;

pub fn routes(channel: &mut Channels) {
    // chat.conversations.{id}, chat.participants.{kind}.{id} and the
    // chat.presence.{id} presence channel.
    musonza_chat::broadcasting::channels::<User>(channel);
}
