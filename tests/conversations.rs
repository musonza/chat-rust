mod common;

use common::user;
use laravel::event;
use laravel::testing::prelude::*;
use musonza_chat::events::{ConversationStarted, ParticipantsJoined, ParticipantsLeft};
use musonza_chat::{
    ChatError, Conversation, ConversationPage, InboxOptions, MessagePage, NewConversation, inbox,
    total_unread,
};

#[laravel::test(app = common::create)]
async fn a_group_conversation_starts_with_its_participants(
    _app: Application,
) -> laravel::Result<()> {
    let events = event::fake();

    let conversation = NewConversation::group([user(1), user(2), user(3)])
        .name("Weekend trip")
        .start()
        .await?;

    assert_eq!(conversation.name.as_deref(), Some("Weekend trip"));
    assert!(conversation.private);
    assert!(!conversation.is_direct());

    let who: Vec<_> = conversation
        .participants()
        .await?
        .iter()
        .map(|p| p.who())
        .collect();
    assert_eq!(who, [user(1), user(2), user(3)]);

    events.assert_dispatched::<ConversationStarted>();
    events.assert_dispatched_where::<ParticipantsJoined>(|e| e.participants.len() == 3);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn duplicate_participants_are_added_once(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(1), user(2), user(1)])
        .start()
        .await?;

    assert_eq!(conversation.participants().await?.len(), 2);

    conversation.add_participants(&[user(2), user(3)]).await?;
    assert_eq!(conversation.participants().await?.len(), 3);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_empty_conversation_is_rejected(_app: Application) -> laravel::Result<()> {
    let error = NewConversation::group(Vec::<musonza_chat::ParticipantRef>::new())
        .start()
        .await
        .expect_err("no participants");

    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NoParticipants)
    ));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn there_is_one_direct_conversation_per_pair(_app: Application) -> laravel::Result<()> {
    let first = NewConversation::direct(&user(1), &user(2)).start().await?;
    assert!(first.is_direct());

    // Same pair, either order.
    let error = NewConversation::direct(&user(2), &user(1))
        .start()
        .await
        .expect_err("a second direct conversation");

    match error.downcast_ref::<ChatError>() {
        Some(ChatError::DirectConversationExists { conversation_id }) => {
            assert_eq!(*conversation_id, first.id)
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let found = Conversation::between(&user(2), &user(1))
        .await?
        .expect("found");
    assert_eq!(found.id, first.id);

    let again = Conversation::find_or_start_direct(&user(1), &user(2)).await?;
    assert_eq!(again.id, first.id);

    assert!(Conversation::between(&user(1), &user(3)).await?.is_none());

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_participant_has_one_conversation_with_themselves(
    _app: Application,
) -> laravel::Result<()> {
    let mut notes = Conversation::find_or_start_direct(&user(1), &user(1)).await?;
    assert!(notes.is_direct());
    assert_eq!(notes.participant_count().await?, 1);

    let again = Conversation::find_or_start_direct(&user(1), &user(1)).await?;
    assert_eq!(again.id, notes.id);
    let error = NewConversation::direct(&user(1), &user(1))
        .created_by(&user(1))
        .start()
        .await
        .expect_err("they already have one");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::DirectConversationExists { conversation_id }) if *conversation_id == notes.id
    ));

    // It is not mixed up with other people's, or with their other DMs.
    let bobs = Conversation::find_or_start_direct(&user(2), &user(2)).await?;
    let dm = Conversation::find_or_start_direct(&user(1), &user(2)).await?;
    assert_ne!(bobs.id, notes.id);
    assert_ne!(dm.id, notes.id);
    assert_eq!(dm.participant_count().await?, 2);

    notes.send(&user(1), "Book the flights").await?;
    let page = notes.messages_for(&user(1), MessagePage::latest(5)).await?;
    assert_eq!(page[0].body, "Book the flights");
    assert_eq!(notes.unread_count(&user(1)).await?, 0);
    assert_eq!(total_unread(&user(1)).await?, 0);
    let entries = inbox(&user(1), InboxOptions::default()).await?;
    let entry = entries.iter().find(|e| e.conversation.id == notes.id);
    assert_eq!(entry.expect("listed in the inbox").unread_count, 0);

    // Nobody else can be let in, and nobody can leave.
    for result in [
        notes.add_participants(&[user(2)]).await,
        notes.remove_participants(&[user(1)]).await,
    ] {
        assert!(matches!(
            result.expect_err("fixed").downcast_ref::<ChatError>(),
            Some(ChatError::DirectConversationIsFixed)
        ));
    }

    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_direct_conversation_is_not_started_by_an_outsider(
    _app: Application,
) -> laravel::Result<()> {
    for other in [user(1), user(2)] {
        let error = NewConversation::direct(&user(1), &other)
            .created_by(&user(3))
            .start()
            .await
            .expect_err("not theirs to start");

        assert!(matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::InvalidDirectParticipants)
        ));
    }

    Ok(())
}

#[laravel::test(app = common::create)]
async fn direct_conversations_keep_their_two_members(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::direct(&user(1), &user(2)).start().await?;

    let error = conversation
        .add_participants(&[user(3)])
        .await
        .expect_err("fixed");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::DirectConversationIsFixed)
    ));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn removing_a_participant_keeps_their_messages(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;

    let message = conversation.send(&user(3), "Bye all").await?;
    conversation.remove_participants(&[user(3)]).await?;

    assert!(!conversation.has_participant(&user(3)).await?);
    events.assert_dispatched_where::<ParticipantsLeft>(|e| e.participants == [user(3)]);

    let messages = conversation
        .messages_for(&user(1), Default::default())
        .await?;
    assert_eq!(messages[0].id, message.id);
    assert_eq!(messages[0].sender(), user(3));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn public_conversations_are_listed(_app: Application) -> laravel::Result<()> {
    let public = NewConversation::group([user(1)])
        .name("Lobby")
        .public()
        .start()
        .await?;
    NewConversation::group([user(1)])
        .name("Secret")
        .start()
        .await?;

    let listed: Vec<i64> = Conversation::public(ConversationPage::latest(10))
        .await?
        .iter()
        .map(|c| c.id)
        .collect();

    assert!(listed.contains(&public.id));
    assert_eq!(listed.len(), 1);

    Ok(())
}

#[test]
fn participant_refs_print_as_kind_and_id() {
    assert_eq!(user(42).to_string(), "user:42");
}

#[laravel::test(app = common::create)]
async fn large_groups_start_change_and_shrink_in_bulk(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group((1..=1_200).map(user))
        .start()
        .await?;
    let who: Vec<_> = conversation
        .participants()
        .await?
        .iter()
        .map(|p| p.who())
        .collect();
    assert_eq!(who, (1..=1_200).map(user).collect::<Vec<_>>());

    let events = event::fake();
    let more: Vec<_> = (1_199..=1_202).map(user).collect();
    conversation.add_participants(&more).await?;
    events.assert_dispatched_where::<ParticipantsJoined>(|e| {
        e.participants == [user(1_201), user(1_202)]
    });

    let leaving: Vec<_> = (3..=1_300).map(user).collect();
    conversation.remove_participants(&leaving).await?;
    assert_eq!(conversation.participants().await?.len(), 2);
    events.assert_dispatched_where::<ParticipantsLeft>(|e| e.participants.len() == 1_200);

    Ok(())
}
