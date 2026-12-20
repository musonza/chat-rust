mod common;

use common::user;
use laravel::event;
use laravel::testing::prelude::*;
use musonza_chat::events::{MessageReactionAdded, MessageReactionRemoved};
use musonza_chat::{ChatError, Message, NewConversation, ReactionSummary};

fn summary(reaction: &str, count: u64, reacted: bool) -> ReactionSummary {
    ReactionSummary {
        reaction: reaction.into(),
        count,
        reacted,
    }
}

#[laravel::test(app = common::create)]
async fn participants_react_once_per_reaction(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let message = conversation.send(&user(1), "Lunch?").await?;

    assert!(message.react(&user(2), "👍").await?);
    assert!(!message.react(&user(2), "👍").await?, "a repeat is a no-op");
    assert!(message.react(&user(3), "👍").await?);
    assert!(message.react(&user(3), "🍕").await?);

    assert_eq!(message.reactions().await?.len(), 3);
    assert!(message.has_reacted(&user(3), Some("🍕")).await?);
    assert!(message.has_reacted(&user(2), None).await?);
    assert!(!message.has_reacted(&user(1), None).await?);

    events.assert_dispatched_times::<MessageReactionAdded>(3);
    events.assert_dispatched_where::<MessageReactionAdded>(|e| {
        e.message_id == message.id && e.by == user(3) && e.reaction == "🍕"
    });

    Ok(())
}

#[laravel::test(app = common::create)]
async fn reactions_can_be_removed_and_toggled(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Done!").await?;

    message.react(&user(2), "🎉").await?;
    assert!(message.unreact(&user(2), "🎉").await?);
    assert!(!message.unreact(&user(2), "🎉").await?);
    events.assert_dispatched_times::<MessageReactionRemoved>(1);

    assert!(message.toggle_reaction(&user(2), "❤️").await?);
    assert!(message.has_reacted(&user(2), Some("❤️")).await?);
    assert!(!message.toggle_reaction(&user(2), "❤️").await?);
    assert!(!message.has_reacted(&user(2), None).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn only_participants_can_react(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Private").await?;

    let error = message.react(&user(9), "👀").await.expect_err("outsider");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));

    let error = message.react(&user(2), " ").await.expect_err("blank");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::InvalidReaction)
    ));

    let long = "x".repeat(51);
    let error = message.react(&user(2), &long).await.expect_err("too long");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::InvalidReaction)
    ));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn summaries_group_reactions_for_the_viewer(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let first = conversation.send(&user(1), "First").await?;
    let second = conversation.send(&user(1), "Second").await?;
    let quiet = conversation.send(&user(1), "No reactions").await?;

    first.react(&user(2), "😂").await?;
    first.react(&user(3), "👍").await?;
    first.react(&user(1), "👍").await?;
    second.react(&user(3), "🔥").await?;

    assert_eq!(
        first.reaction_summary(&user(2)).await?,
        [summary("👍", 2, false), summary("😂", 1, true)]
    );

    let all = Message::reaction_summaries(&[first.id, second.id, quiet.id], &user(3)).await?;
    assert_eq!(
        all[&first.id],
        [summary("👍", 2, true), summary("😂", 1, false)]
    );
    assert_eq!(all[&second.id], [summary("🔥", 1, true)]);
    assert!(!all.contains_key(&quiet.id));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_message_keeps_reactions_from_people_who_left(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let message = conversation.send(&user(1), "Farewell").await?;
    message.react(&user(2), "👋").await?;

    conversation.remove_participants(&[user(2)]).await?;

    assert_eq!(
        message.reaction_summary(&user(1)).await?,
        [summary("👋", 1, false)]
    );

    Ok(())
}
