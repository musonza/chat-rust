mod common;

use common::user;
use laravel::event;
use laravel::model::row;
use laravel::testing::prelude::*;
use musonza_chat::events::MessageSent;
use musonza_chat::{
    ChatError, InboxOptions, MAX_UNREAD_COUNT, Message, MessagePage, NewConversation,
    OutgoingMessage, inbox, total_unread,
};
use serde_json::json;

#[laravel::test(app = common::create)]
async fn participants_can_send_messages(_app: Application) -> laravel::Result<()> {
    let events = event::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;

    let message = conversation.send(&user(1), "Hello").await?;

    assert_eq!(message.body, "Hello");
    assert_eq!(message.kind, "text");
    assert!(message.is_from(&user(1)));
    assert_eq!(conversation.last_message_id, Some(message.id));
    assert!(conversation.last_message_at.is_some());

    events.assert_dispatched_where::<MessageSent>(|e| {
        e.message_id == message.id && e.sender == user(1)
    });

    Ok(())
}

#[laravel::test(app = common::create)]
async fn messages_can_carry_a_type_and_data(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    let message = conversation
        .send(
            &user(1),
            OutgoingMessage::text("photo.jpg")
                .kind("image")
                .data(json!({ "url": "https://example.com/photo.jpg" })),
        )
        .await?;

    assert_eq!(message.kind, "image");
    assert_eq!(
        message.data,
        Some(json!({ "url": "https://example.com/photo.jpg" }))
    );

    Ok(())
}

#[laravel::test(app = common::create)]
async fn outsiders_and_empty_messages_are_rejected(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    let error = conversation
        .send(&user(9), "Hi")
        .await
        .expect_err("not a member");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));

    let error = conversation.send(&user(1), "   ").await.expect_err("empty");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::EmptyMessage)
    ));

    let error = conversation
        .messages_for(&user(9), MessagePage::default())
        .await
        .expect_err("not a member");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn messages_page_newest_first_by_cursor(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;

    for n in 1..=5 {
        conversation.send(&user(1), format!("Message {n}")).await?;
    }

    let first = conversation
        .messages_for(&user(2), MessagePage::latest(2))
        .await?;
    let bodies: Vec<_> = first.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["Message 5", "Message 4"]);

    let next = conversation
        .messages_for(&user(2), MessagePage::before(first[1].id, 10))
        .await?;
    let bodies: Vec<_> = next.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["Message 3", "Message 2", "Message 1"]);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn unread_counts_follow_each_readers_position(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .start()
        .await?;

    conversation.send(&user(1), "One").await?;
    conversation.send(&user(1), "Two").await?;

    // The sender has read their own messages.
    assert_eq!(conversation.unread_count(&user(1)).await?, 0);
    assert_eq!(conversation.unread_count(&user(2)).await?, 2);
    assert_eq!(conversation.unread_count(&user(3)).await?, 2);

    conversation.mark_read(&user(2)).await?;
    assert_eq!(conversation.unread_count(&user(2)).await?, 0);
    assert_eq!(conversation.unread_count(&user(3)).await?, 2);

    conversation.send(&user(3), "Three").await?;
    assert_eq!(conversation.unread_count(&user(1)).await?, 1);
    assert_eq!(conversation.unread_count(&user(2)).await?, 1);
    // Replying moves the replier's read position past everything before it.
    assert_eq!(conversation.unread_count(&user(3)).await?, 0);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn new_members_do_not_inherit_old_unread_messages(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(1), "Before you joined").await?;

    conversation.add_participants(&[user(3)]).await?;
    assert_eq!(conversation.unread_count(&user(3)).await?, 0);

    conversation.send(&user(1), "Welcome").await?;
    assert_eq!(conversation.unread_count(&user(3)).await?, 1);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn clearing_hides_history_for_one_participant(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;
    conversation.send(&user(1), "Old").await?;
    conversation.send(&user(2), "Older reply").await?;

    conversation.clear(&user(1)).await?;

    assert!(
        conversation
            .messages_for(&user(1), MessagePage::default())
            .await?
            .is_empty()
    );
    assert_eq!(
        conversation
            .messages_for(&user(2), MessagePage::default())
            .await?
            .len(),
        2
    );

    conversation.send(&user(2), "New").await?;
    let visible = conversation
        .messages_for(&user(1), MessagePage::default())
        .await?;
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].body, "New");
    assert_eq!(conversation.unread_count(&user(1)).await?, 1);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_inbox_lists_recent_conversations_with_unread_counts(
    _app: Application,
) -> laravel::Result<()> {
    let mut quiet = NewConversation::direct(&user(1), &user(2)).start().await?;
    let mut busy = NewConversation::group([user(1), user(3), user(4)])
        .name("Team")
        .start()
        .await?;
    let mut archived = NewConversation::direct(&user(1), &user(5)).start().await?;

    quiet.send(&user(2), "Hi").await?;
    busy.send(&user(3), "One").await?;
    busy.send(&user(4), "Two").await?;
    archived.send(&user(5), "Hidden").await?;
    archived.archive(&user(1)).await?;

    let entries = inbox(&user(1), InboxOptions::default()).await?;
    let rows: Vec<_> = entries
        .iter()
        .map(|e| (e.conversation.id, e.unread_count))
        .collect();
    assert_eq!(rows, [(busy.id, 2), (quiet.id, 1)]);

    let entries = inbox(
        &user(1),
        InboxOptions {
            archived: true,
            ..Default::default()
        },
    )
    .await?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].conversation.id, archived.id);
    assert!(entries[0].participant.is_archived());

    // Archived conversations still count toward the total.
    assert_eq!(total_unread(&user(1)).await?, 4);

    archived.unarchive(&user(1)).await?;
    assert_eq!(inbox(&user(1), InboxOptions::default()).await?.len(), 3);

    Ok(())
}

#[laravel::test(app = common::create)]
async fn unread_counts_stop_at_one_hundred(_app: Application) -> laravel::Result<()> {
    let busy = NewConversation::group([user(1), user(2)]).start().await?;
    let mut quiet = NewConversation::group([user(1), user(2)]).start().await?;
    let fill = |count: i64| {
        Message::insert((0..count).map(move |n| {
            row!(Message {
                conversation_id: busy.id,
                sender_type: "user",
                sender_id: "1",
                body: format!("{n}"),
            })
        }))
    };

    fill(99).await?;
    quiet
        .send(&user(1), OutgoingMessage::text("Hi").mention(&user(2)))
        .await?;
    assert_eq!(busy.unread_count(&user(2)).await?, 99);
    assert_eq!(total_unread(&user(2)).await?, 100);

    fill(1).await?;
    assert_eq!(busy.unread_count(&user(2)).await?, 100);
    fill(20).await?;
    assert_eq!(busy.unread_count(&user(2)).await?, MAX_UNREAD_COUNT);
    assert_eq!(busy.unread_count(&user(1)).await?, 0);
    assert_eq!(total_unread(&user(2)).await?, 101);

    let entries = inbox(&user(2), InboxOptions::default()).await?;
    let count = |id: i64| {
        let entry = entries.iter().find(|e| e.conversation.id == id).unwrap();
        (entry.unread_count, entry.unread_mention_count)
    };
    assert_eq!(count(busy.id), (100, 0));
    assert_eq!(count(quiet.id), (1, 1));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn unread_counts_are_right_across_many_conversations(
    _app: Application,
) -> laravel::Result<()> {
    let (me, other) = (user(1), user(2));
    let mut expected = Vec::new();

    // More conversations than are counted at once, each with its own mix.
    for number in 0..30_u64 {
        let mut group = NewConversation::group([me.clone(), other.clone()])
            .start()
            .await?;
        let mut unread = 0;
        let mut mentions = 0;

        if number % 5 != 0 {
            group.send(&other, "seen").await?;
            match number % 3 {
                0 => group.mark_read(&me).await?,
                1 => group.clear(&me).await?,
                _ => {
                    group.send(&me, "mine").await?;
                }
            }
            for index in 0..number % 7 {
                let mut message = OutgoingMessage::text("new");
                if index % 2 == 0 {
                    message = message.mention(&me);
                }
                let mut sent = group.send(&other, message).await?;
                match (number + index) % 4 {
                    0 => sent.unsend(&other).await?,
                    1 => {
                        sent.delete_for(&me).await?;
                    }
                    _ => {
                        unread += 1;
                        mentions += i64::from(index % 2 == 0);
                    }
                }
            }
        }
        expected.push((group.id, unread, mentions));
    }

    let entries = inbox(
        &me,
        InboxOptions {
            limit: 100,
            ..Default::default()
        },
    )
    .await?;
    let mut counts: Vec<_> = entries
        .iter()
        .map(|e| (e.conversation.id, e.unread_count, e.unread_mention_count))
        .collect();
    counts.sort_unstable();

    assert_eq!(counts, expected);
    assert_eq!(
        total_unread(&me).await?,
        expected.iter().map(|(_, unread, _)| unread).sum::<i64>()
    );

    Ok(())
}
