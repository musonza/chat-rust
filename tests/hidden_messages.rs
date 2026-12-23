//! What someone can do to a message they can't see: one from before they
//! joined, or one they deleted for themselves.

mod common;

use common::user;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, NewConversation};

fn assert_not_found<T: std::fmt::Debug>(result: laravel::Result<T>) {
    let error = result.unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::MessageNotFound)
        ),
        "unexpected error: {error}"
    );
}

#[laravel::test(app = common::create)]
async fn messages_from_before_someone_joined_are_out_of_reach(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let message = conversation.send(&user(1), "Before Carol").await?;
    message.pin(&user(2)).await?;
    conversation.add_participants(&[user(3)]).await?;

    assert_not_found(message.react(&user(3), "👍").await);
    assert_not_found(message.toggle_reaction(&user(3), "👍").await);
    assert_not_found(message.pin(&user(3)).await);
    assert_not_found(message.unpin(&user(3)).await);
    assert_not_found(message.flag(&user(3), None).await);

    assert!(message.reactions().await?.is_empty());
    assert!(message.is_pinned().await?);
    assert!(!message.is_flagged().await?);

    // Bob was there.
    assert!(message.react(&user(2), "👍").await?);
    assert!(message.flag(&user(2), None).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn deleting_a_message_for_yourself_puts_it_out_of_reach(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let message = conversation.send(&user(1), "Hi").await?;
    message.react(&user(2), "👍").await?;
    message.flag(&user(2), None).await?;
    message.delete_for(&user(2)).await?;

    assert_not_found(message.react(&user(2), "🎉").await);
    assert_not_found(message.pin(&user(2)).await);

    // What they left on it before can still be taken back.
    assert!(message.unreact(&user(2), "👍").await?);
    assert!(message.unflag(&user(2)).await?);

    message.restore_for(&user(2)).await?;
    assert!(message.react(&user(2), "🎉").await?);

    Ok(())
}
