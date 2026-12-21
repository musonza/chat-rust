use laravel::db::seeder;
use laravel::model::create;
use musonza_chat::{Conversation, NewConversation, OutgoingMessage};

use crate::chat::ada;
use crate::models::User;

/// Four people, a group with Ada in it, and a direct conversation with some
/// history, so the demo has something to show on first sign-in.
#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    let mut people = Vec::new();
    for (name, email) in [
        ("Alice Moyo", "alice@example.com"),
        ("Bob Ncube", "bob@example.com"),
        ("Carol Dube", "carol@example.com"),
        ("Dan Sibanda", "dan@example.com"),
    ] {
        people.push(create!(User::factory() { name: name, email: email }).await?);
    }
    let [alice, bob, carol, dan] = &people[..] else {
        unreachable!()
    };

    let mut team = NewConversation::group([alice, bob, carol, dan])
        .name("Launch team")
        .created_by(alice)
        .start()
        .await?;
    team.add_participants(&[ada()]).await?;
    team.send(alice, "Morning all! The chat demo is live.").await?;
    team.send(bob, "Nice. Can I edit messages now?").await?;
    team.send(carol, "Yes, hover one of yours. You can unsend too.").await?;
    team.send(dan, "@ada what can you do?").await?;

    let mut dm = Conversation::find_or_start_direct(alice, bob).await?;
    dm.send(bob, "Lunch at 1?").await?;
    dm.send(alice, OutgoingMessage::text("Sounds good 👍")).await?;

    Conversation::find_or_start_direct(alice, &ada()).await?;

    Ok(())
}
