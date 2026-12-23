//! Two requests doing the same thing at the same moment. Each check-then-insert
//! path below runs twice concurrently, so both calls pass the "already there?"
//! check and the second insert hits the table's unique index.

mod common;

use common::user;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, Conversation, Message, NewConversation};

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

#[laravel::test(app = common::create)]
async fn a_late_edit_or_unsend_keeps_a_removed_message_removed(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = conversation.send(&user(1), "Rude").await?;
    // Loaded before a moderator removes it, like a slow request's copy.
    let (mut edited, mut unsent, mut removed_again) =
        (message.clone(), message.clone(), message.clone());
    assert!(message.remove().await?);
    let removed = Message::find_or_fail(message.id).await?;

    for error in [
        edited.edit(&user(1), "Rude again").await.unwrap_err(),
        unsent.unsend(&user(1)).await.unwrap_err(),
    ] {
        assert!(matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::MessageUnsent)
        ));
    }
    assert!(!removed_again.remove().await?, "a repeat is a no-op");

    let stored = Message::find_or_fail(message.id).await?;
    assert_eq!(stored.body, "");
    assert_eq!(stored.edited_at, None);
    assert!(stored.removed_at.is_some());
    assert_eq!(stored.removed_at, removed.removed_at);
    assert_eq!(stored.unsent_at, removed.unsent_at);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_edit_and_a_removal_at_once_leave_the_message_removed(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    for _ in 0..10 {
        let mut message = conversation.send(&user(1), "Rude").await?;
        let mut copy = message.clone();
        let sender = user(1);

        let (edited, removed) = tokio::join!(copy.edit(&sender, "Rude again"), message.remove());

        assert!(removed?);
        if let Err(error) = edited {
            assert!(matches!(
                error.downcast_ref::<ChatError>(),
                Some(ChatError::MessageUnsent)
            ));
        }
        let stored = Message::find_or_fail(message.id).await?;
        assert_eq!(stored.body, "");
        assert!(stored.removed_at.is_some());
    }

    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_edit_compares_with_the_text_as_it_is_now(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = conversation.send(&user(1), "First").await?;
    let mut stale = message.clone();
    message.edit(&user(1), "Second").await?;

    assert!(stale.edit(&user(1), "First").await?);
    assert_eq!(Message::find_or_fail(message.id).await?.body, "First");
    assert_eq!(stale.body, "First");

    Ok(())
}

#[laravel::test(app = common::create)]
async fn reacting_and_pinning_check_the_message_as_it_is_now(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut message = conversation.send(&user(1), "Oops").await?;
    let stale = message.clone();
    message.unsend(&user(1)).await?;

    for error in [
        stale.react(&user(2), "👍").await.unwrap_err(),
        stale.pin(&user(2)).await.unwrap_err(),
    ] {
        assert!(matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::MessageUnsent)
        ));
    }
    assert!(stale.reactions().await?.is_empty());
    assert!(!stale.is_pinned().await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_new_member_starts_after_the_newest_message(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    // Loaded before the message, like a slow request's copy.
    let stale = conversation.clone();
    conversation.send(&user(1), "Before Carol").await?;

    stale.add_participants(&[user(3)]).await?;
    assert!(
        conversation
            .messages_for(&user(3), Default::default())
            .await?
            .is_empty()
    );
    assert_eq!(conversation.unread_count(&user(3)).await?, 0);

    conversation.send(&user(1), "After Carol").await?;
    assert_eq!(conversation.unread_count(&user(3)).await?, 1);

    Ok(())
}
