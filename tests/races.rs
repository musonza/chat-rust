//! Two requests doing the same thing at the same moment. Each check-then-insert
//! path below runs twice concurrently, so both calls pass the "already there?"
//! check and the second insert hits the table's unique index.

mod common;

use common::user;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, Conversation, NewConversation};

#[laravel::test(app = common::create)]
async fn starting_the_same_direct_conversation_twice_gives_one(
    _app: Application,
) -> laravel::Result<()> {
    let (one, two) = (user(1), user(2));
    let (a, b) = tokio::join!(
        Conversation::find_or_start_direct(&one, &two),
        Conversation::find_or_start_direct(&two, &one),
    );

    assert_eq!(a?.id, b?.id);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_racing_direct_start_reports_the_existing_conversation(
    _app: Application,
) -> laravel::Result<()> {
    let (one, two) = (user(1), user(2));
    let (a, b) = tokio::join!(
        NewConversation::direct(&one, &two).start(),
        NewConversation::direct(&two, &one).start(),
    );

    let (winner, loser) = match (a, b) {
        (Ok(winner), Err(loser)) | (Err(loser), Ok(winner)) => (winner, loser),
        other => panic!("expected exactly one to win: {other:?}"),
    };
    match loser.downcast_ref::<ChatError>() {
        Some(ChatError::DirectConversationExists { conversation_id }) => {
            assert_eq!(*conversation_id, winner.id)
        }
        _ => panic!("unexpected error: {loser}"),
    }

    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_same_reaction_flag_or_delete_twice_counts_once(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let two = user(2);
    let message = conversation.send(&user(1), "Race me").await?;

    let (a, b) = tokio::join!(message.react(&two, "🔥"), message.react(&two, "🔥"));
    assert_eq!([a?, b?].iter().filter(|added| **added).count(), 1);
    assert_eq!(message.reaction_summary(&user(2)).await?[0].count, 1);

    let (a, b) = tokio::join!(message.flag(&two, None), message.flag(&two, None));
    assert_eq!([a?, b?].iter().filter(|added| **added).count(), 1);
    assert_eq!(message.flags().await?.len(), 1);

    let (a, b) = tokio::join!(message.delete_for(&two), message.delete_for(&two));
    assert_eq!([a?, b?].iter().filter(|deleted| **deleted).count(), 1);
    assert!(message.is_deleted_for(&user(2)).await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_late_read_or_clear_never_moves_back(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(1), "One").await?;
    // Loaded before the second message, like a slow request's copy.
    let stale = conversation.clone();
    conversation.send(&user(1), "Two").await?;

    conversation.mark_read(&user(2)).await?;
    stale.mark_read(&user(2)).await?;
    assert_eq!(conversation.unread_count(&user(2)).await?, 0);

    conversation.clear(&user(2)).await?;
    stale.clear(&user(2)).await?;
    let left = conversation
        .messages_for(&user(2), Default::default())
        .await?;
    assert!(left.is_empty());

    Ok(())
}
