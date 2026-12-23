use laravel::broadcast::Channels;

use crate::models::User;

pub fn routes(channel: &mut Channels) {
    // chat.conversations.{id}.{version}, chat.participants.{kind}.{id} and the
    // chat.presence.{id}.{version} presence channel.
    musonza_chat::broadcasting::channels::<User>(channel);
}
