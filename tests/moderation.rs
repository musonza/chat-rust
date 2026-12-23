mod common;

use common::user;
use laravel::event;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use musonza_chat::events::{
    MessageDeletedForParticipant, MessageFlagged, MessageRemoved, MessageUnflagged,
};
use musonza_chat::{
    ChatError, FlaggedPage, InboxOptions, Message, MessagePage, NewConversation, OutgoingMessage,
    inbox, mentions_of, total_unread,
};
use serde_json::json;

fn bodies(messages: &[Message]) -> Vec<&str> {
    messages.iter().map(|m| m.body.as_str()).collect()
}

#[laravel::test(app = common::create)]
async fn deleting_a_message_hides_it_for_that_participant_only(
    _app: Application,
) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    conversation.send(&user(1), "One").await?;
    let two = conversation.send(&user(1), "Two").await?;
    conversation.send(&user(1), "Three").await?;

    assert!(two.delete_for(&user(2)).await?);
    assert!(!two.delete_for(&user(2)).await?, "a repeat is a no-op");
    assert!(two.is_deleted_for(&user(2)).await?);
    assert!(!two.is_deleted_for(&user(3)).await?);

    let page = MessagePage::default();
    assert_eq!(
        bodies(&conversation.messages_for(&user(2), page).await?),
        ["Three", "One"]
    );
    assert_eq!(
        bodies(&conversation.messages_for(&user(3), page).await?),
        ["Three", "Two", "One"]
    );

    events.assert_dispatched_times::<MessageDeletedForParticipant>(1);
    events.assert_dispatched_where::<MessageDeletedForParticipant>(|e| {
        e.message_id == two.id && e.participant == user(2)
    });

    // The sender can delete their own message for themselves too.
    assert!(two.delete_for(&user(1)).await?);
    assert_eq!(
        bodies(&conversation.messages_for(&user(1), page).await?),
        ["Three", "One"]
    );

    Ok(())
}

#[laravel::test(app = common::create)]
async fn deleted_messages_leave_unread_counts(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let spam = conversation.send(&user(1), "Spam").await?;
    conversation.send(&user(1), "Real").await?;

    assert_eq!(conversation.unread_count(&user(2)).await?, 2);
    spam.delete_for(&user(2)).await?;

    assert_eq!(conversation.unread_count(&user(2)).await?, 1);
    assert_eq!(total_unread(&user(2)).await?, 1);
    assert_eq!(
        inbox(&user(2), InboxOptions::default()).await?[0].unread_count,
        1
    );

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_deleted_message_can_be_restored(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Oops").await?;

    message.delete_for(&user(2)).await?;
    assert!(message.restore_for(&user(2)).await?);
    assert!(!message.restore_for(&user(2)).await?);

    let seen = conversation
        .messages_for(&user(2), MessagePage::default())
        .await?;
    assert_eq!(bodies(&seen), ["Oops"]);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn only_participants_can_delete_for_themselves(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Private").await?;

    let error = message.delete_for(&user(9)).await.expect_err("outsider");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn participants_flag_messages_once(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let message = conversation.send(&user(1), "Buy now!!!").await?;

    assert!(!message.is_flagged().await?);
    assert!(message.flag(&user(2), Some("  spam  ")).await?);
    assert!(
        !message.flag(&user(2), Some("again")).await?,
        "the first report stands"
    );
    assert!(message.flag(&user(3), None).await?);

    let flags = message.flags().await?;
    assert_eq!(flags.len(), 2);
    assert_eq!(flags[0].who(), user(2));
    assert_eq!(flags[0].reason.as_deref(), Some("spam"));
    assert_eq!(flags[1].reason, None);

    assert!(message.is_flagged().await?);
    assert!(message.is_flagged_by(&user(3)).await?);
    assert!(!message.is_flagged_by(&user(1)).await?);

    events.assert_dispatched_times::<MessageFlagged>(2);
    events.assert_dispatched_where::<MessageFlagged>(|e| {
        e.message_id == message.id && e.by == user(2) && e.reason.as_deref() == Some("spam")
    });

    Ok(())
}

#[laravel::test(app = common::create)]
async fn flags_can_be_withdrawn_and_toggled(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Hmm").await?;

    message.flag(&user(2), None).await?;
    assert!(message.unflag(&user(2)).await?);
    assert!(!message.unflag(&user(2)).await?);
    events.assert_dispatched_times::<MessageUnflagged>(1);

    assert!(message.toggle_flag(&user(2)).await?);
    assert!(message.is_flagged_by(&user(2)).await?);
    assert!(!message.toggle_flag(&user(2)).await?);
    assert!(!message.is_flagged().await?);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn flags_are_checked(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let message = conversation.send(&user(1), "Mine").await?;

    let error = message.flag(&user(1), None).await.expect_err("own message");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::CannotFlagOwnMessage)
    ));

    let error = message.flag(&user(9), None).await.expect_err("outsider");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));

    let long = "x".repeat(501);
    let error = message
        .flag(&user(2), Some(&long))
        .await
        .expect_err("too long");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::InvalidFlagReason)
    ));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_moderation_queue_is_empty_without_flags(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    conversation.send(&user(1), "Nothing to see").await?;

    assert!(
        Message::most_flagged(1, FlaggedPage::first(10))
            .await?
            .is_empty()
    );

    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_moderation_queue_lists_the_most_flagged_first(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3), user(4)])
        .start()
        .await?;
    let once = conversation.send(&user(1), "Once").await?;
    let thrice = conversation.send(&user(1), "Thrice").await?;
    let twice = conversation.send(&user(1), "Twice").await?;
    conversation.send(&user(1), "Clean").await?;

    once.flag(&user(2), None).await?;
    for who in [2, 3, 4] {
        thrice.flag(&user(who), None).await?;
    }
    for who in [2, 3] {
        twice.flag(&user(who), None).await?;
    }

    let queue = Message::most_flagged(1, FlaggedPage::first(10)).await?;
    let summary: Vec<_> = queue
        .iter()
        .map(|f| (f.message.body.as_str(), f.flag_count))
        .collect();
    assert_eq!(summary, [("Thrice", 3), ("Twice", 2), ("Once", 1)]);

    let queue = Message::most_flagged(2, FlaggedPage::first(1)).await?;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].message.id, thrice.id);

    // Withdrawn flags stop counting.
    for who in [2, 3] {
        thrice.unflag(&user(who)).await?;
    }
    once.unflag(&user(2)).await?;
    let queue = Message::most_flagged(0, FlaggedPage::first(10)).await?;
    let summary: Vec<_> = queue
        .iter()
        .map(|f| (f.message.body.as_str(), f.flag_count))
        .collect();
    assert_eq!(summary, [("Twice", 2), ("Thrice", 1)]);

    let mine = Message::flagged_by(&[once.id, thrice.id, twice.id], &user(4)).await?;
    assert_eq!(mine.len(), 1);
    assert!(mine.contains(&thrice.id));

    Ok(())
}

fn encrypting() -> Application {
    common::configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

#[laravel::test(app = encrypting)]
async fn moderators_read_flagged_messages_as_plain_text(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let spam = conversation.send(&user(1), "Buy now").await?;
    conversation.send(&user(1), "Hidden from 2").await?;
    spam.flag(&user(2), Some("Spam")).await?;

    let queue = Message::most_flagged(1, FlaggedPage::first(10)).await?;
    assert_eq!(queue[0].message.body, "Buy now");

    let latest = conversation
        .messages_for(&user(2), MessagePage::latest(1))
        .await?;
    latest[0].delete_for(&user(2)).await?;
    let left = conversation
        .messages_for(&user(2), MessagePage::latest(10))
        .await?;
    assert_eq!(bodies(&left), ["Buy now"]);

    Ok(())
}

fn with_edit_window() -> Application {
    common::configure()
        .with_env("CHAT_EDIT_WINDOW_MINUTES", "5")
        .create()
}

#[laravel::test(app = with_edit_window)]
async fn a_moderator_can_remove_any_message(app: Application) -> laravel::Result<()> {
    let broadcasts = laravel::broadcast::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let mut message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("Buy cheap watches @carol")
                .data(json!({ "link": "https://spam.example" }))
                .mention(&user(3)),
        )
        .await?;
    message.react(&user(2), "👎").await?;
    message.pin(&user(2)).await?;
    message.flag(&user(2), Some("spam")).await?;

    // The sender left, and the edit window closed: they couldn't unsend it now.
    conversation.remove_participants(&[user(1)]).await?;
    app.travel(10.minutes());

    assert!(message.remove().await?);
    assert!(!message.remove().await?, "removing twice is a no-op");
    assert!(message.is_unsent());
    assert!(message.removed_at.is_some());

    let seen = conversation
        .messages_for(&user(2), MessagePage::latest(10))
        .await?;
    assert_eq!(seen[0].id, message.id);
    assert_eq!(seen[0].body, "");
    assert!(seen[0].data.is_none());
    assert!(seen[0].removed_at.is_some());
    assert!(message.reactions().await?.is_empty());
    assert!(
        conversation
            .pinned_messages(&user(2), MessagePage::latest(25))
            .await?
            .is_empty()
    );
    assert!(
        mentions_of(&user(3), MessagePage::latest(10))
            .await?
            .is_empty()
    );
    assert_eq!(conversation.unread_count(&user(3)).await?, 0);
    assert_eq!(message.flags().await?.len(), 1, "flags stay for the record");

    broadcasts.assert_broadcasted_times::<MessageRemoved>(1);
    broadcasts.assert_broadcasted_where::<MessageRemoved>(|b| {
        b.payload["message_id"] == message.id && b.payload.get("by").is_none()
    });

    Ok(())
}

#[laravel::test(app = common::create)]
async fn removed_messages_leave_the_moderation_queue(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;
    let mut spam = conversation.send(&user(1), "Spam").await?;
    let rude = conversation.send(&user(1), "Rude").await?;
    for reporter in [user(2), user(3)] {
        spam.flag(&reporter, None).await?;
        rude.flag(&reporter, None).await?;
    }
    assert_eq!(
        Message::most_flagged(2, FlaggedPage::first(10))
            .await?
            .len(),
        2
    );

    spam.remove().await?;

    let queue = Message::most_flagged(2, FlaggedPage::first(10)).await?;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].message.id, rude.id);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn removing_an_unsent_message_keeps_when_it_was_unsent(
    app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    let mut message = conversation.send(&user(1), "Oops").await?;
    message.unsend(&user(1)).await?;
    // As stored, which can be less precise than the clock.
    let unsent_at = Message::find_or_fail(message.id).await?.unsent_at;

    app.travel(1.hours());
    assert!(message.remove().await?);
    assert_eq!(message.unsent_at, unsent_at);
    assert!(message.removed_at > unsent_at);
    assert!(fails_with_unsent(message.edit(&user(1), "Back").await));

    Ok(())
}

fn fails_with_unsent<T>(result: laravel::Result<T>) -> bool {
    matches!(
        result
            .err()
            .as_ref()
            .and_then(|e| e.downcast_ref::<ChatError>()),
        Some(ChatError::MessageUnsent)
    )
}
