mod common;

use common::{User, user};
use laravel::mail::Address;
use laravel::model::row;
use laravel::notification::{
    self, Mail, Notification, ReceivesMail, ReceivesSlack, ReceivesSms, Slack, Sms,
};
use laravel::queue;
use laravel::sms::PhoneNumber;
use laravel::testing::prelude::*;
use laravel::time::{SignedDuration, ToSpan};
use musonza_chat::notifications::NotifyUnread;
use musonza_chat::{
    Bot, BotTurn, Conversation, DetailsMap, Message, NewConversation, OutgoingMessage,
    ParticipantDetails, ParticipantRef, RegistersBots, RegistersUnreadNotifier, UnreadMessages,
    details_fn,
};
use serde_json::json;

impl ReceivesMail for User {
    fn mail_address(&self) -> Option<Address> {
        Some(Address::new(format!("user{}@example.com", self.id)))
    }
}

impl ReceivesSms for User {
    fn sms_number(&self) -> Option<PhoneNumber> {
        Some(PhoneNumber::new(format!("+1555555{:04}", self.id)))
    }
}

impl ReceivesSlack for User {
    fn slack_route(&self) -> Option<laravel::slack::Route> {
        None
    }
}

impl Notification<User> for UnreadMessages {
    type Channels = (Mail, Sms, Slack);
}

struct Silent;

impl Bot for Silent {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", 1)
    }

    async fn reply(&self, _turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        Ok(None)
    }
}

fn configure() -> laravel::foundation::ApplicationBuilder {
    common::configure().with_services(|app| {
        app.chat_notify_unread(|unread: UnreadMessages| async move {
            let user = User {
                id: unread.recipient.id.parse()?,
            };
            notification::to(&user).send(unread).await?;
            Ok(())
        });
        app.chat_bots().add(Silent);
        app.instance_as::<dyn ParticipantDetails>(details_fn(
            |people: Vec<ParticipantRef>| async move {
                Ok(people
                    .into_iter()
                    .map(|p| {
                        let name = format!("User {}", p.id);
                        (p, json!({ "name": name }))
                    })
                    .collect::<DetailsMap>())
            },
        ));
    })
}

fn create() -> Application {
    configure().create()
}

fn without_previews() -> Application {
    configure()
        .with_env("CHAT_NOTIFY_PREVIEWS", "false")
        .with_env(
            "CHAT_CONVERSATION_URL",
            "https://chat.test/c/{conversation}",
        )
        .create()
}

fn to(id: i64) -> User {
    User { id }
}

#[laravel::test(app = common::create)]
async fn nothing_is_queued_without_a_notifier(_app: Application) -> laravel::Result<()> {
    let jobs = queue::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(1), "Hi").await?;

    jobs.assert_not_pushed::<NotifyUnread>();

    Ok(())
}

#[laravel::test(app = create)]
async fn each_message_queues_a_check_after_the_delay(_app: Application) -> laravel::Result<()> {
    let jobs = queue::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let message = conversation.send(&user(1), "Hi").await?;

    jobs.assert_pushed_times::<NotifyUnread>(1);
    jobs.assert_pushed_where::<NotifyUnread>(|pushed| {
        pushed.job().message_id == message.id && pushed.delay() == 10.minutes()
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn messages_to_yourself_do_not_notify_you(_app: Application) -> laravel::Result<()> {
    let sent = notification::fake();
    let mut notes = Conversation::find_or_start_direct(&user(1), &user(1)).await?;

    // The sync queue runs the check at once.
    notes
        .send(
            &user(1),
            OutgoingMessage::text("Book the flights").mention(&user(1)),
        )
        .await?;

    sent.assert_nothing_sent();

    Ok(())
}

#[laravel::test(app = create)]
async fn a_burst_of_messages_leads_to_one_notification(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2), user(3)])
        .name("Trip")
        .start()
        .await?;

    // Hold the checks back, as a real queue would during the delay.
    let jobs = queue::fake();
    let first = conversation.send(&user(1), "Flights are booked").await?;
    let second = conversation.send(&user(1), "Hotel too").await?;
    jobs.assert_pushed_times::<NotifyUnread>(2);
    drop(jobs);

    // Carol reads before the checks run.
    conversation.mark_read(&user(3)).await?;

    let notifications = notification::fake();
    for message in [&first, &second] {
        NotifyUnread::new(conversation.id, message.id)
            .dispatch()
            .await?;
    }

    notifications.assert_sent_times::<UnreadMessages>(1);
    notifications.assert_sent_to::<UnreadMessages>(&to(2));
    notifications.assert_not_sent_to::<UnreadMessages>(&to(1));
    notifications.assert_not_sent_to::<UnreadMessages>(&to(3));

    let sent = notifications.sent::<UnreadMessages>();
    let unread = sent[0].notification();
    assert_eq!(unread.recipient, user(2));
    assert_eq!(unread.unread_count, 2);
    assert!(!unread.mentioned);
    assert_eq!(unread.subject(), "2 new messages in Trip");
    assert_eq!(
        unread.preview_lines(),
        ["User 1: Flights are booked", "User 1: Hotel too"]
    );

    let mail = sent[0].mail().expect("an email");
    assert_eq!(mail.subject(), "2 new messages in Trip");
    assert!(mail.text().unwrap().contains("User 1: Hotel too"));
    assert!(sent[0].sms().is_some());

    // A newer message gets a new notification.
    let jobs = queue::fake();
    let third = conversation.send(&user(1), "Packing list?").await?;
    drop(jobs);
    NotifyUnread::new(conversation.id, third.id)
        .dispatch()
        .await?;
    notifications.assert_sent_times::<UnreadMessages>(3);

    Ok(())
}

#[laravel::test(app = create)]
async fn bots_are_never_notified(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation
        .add_participants(&[ParticipantRef::new("bot", 1)])
        .await?;

    conversation.send(&user(1), "Hello all").await?;

    // The sync queue runs the check at once.
    notifications.assert_sent_times::<UnreadMessages>(1);
    notifications.assert_sent_to::<UnreadMessages>(&to(2));

    Ok(())
}

#[laravel::test(app = create)]
async fn muted_members_only_hear_about_mentions(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let mut conversation = NewConversation::group([user(1), user(2)])
        .name("Standup")
        .start()
        .await?;

    let muted = conversation.mute(&user(2), None).await?;
    assert!(muted.is_muted());

    conversation.send(&user(1), "Morning").await?;
    notifications.assert_nothing_sent();

    conversation
        .send(
            &user(1),
            OutgoingMessage::text("@bob are you in?").mention(&user(2)),
        )
        .await?;

    notifications.assert_sent_times::<UnreadMessages>(1);
    let sent = notifications.sent::<UnreadMessages>();
    let unread = sent[0].notification();
    assert!(unread.mentioned);
    assert_eq!(unread.unread_count, 2);
    assert_eq!(unread.subject(), "User 1 mentioned you in Standup");

    // Unmuted, plain messages notify again.
    conversation.unmute(&user(2)).await?;
    conversation.send(&user(1), "Never mind").await?;
    notifications.assert_sent_times::<UnreadMessages>(2);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_mute_with_an_end_time_runs_out(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;

    let later = laravel::now().timestamp() + SignedDuration::from_mins(30);
    assert!(conversation.mute(&user(2), Some(later)).await?.is_muted());

    let earlier = laravel::now().timestamp() - SignedDuration::from_mins(1);
    assert!(!conversation.mute(&user(2), Some(earlier)).await?.is_muted());

    assert!(!conversation.unmute(&user(2)).await?.is_muted());

    Ok(())
}

#[laravel::test(app = without_previews)]
async fn previews_can_be_left_out(_app: Application) -> laravel::Result<()> {
    let notifications = notification::fake();
    let mut conversation = NewConversation::direct(&user(1), &user(2)).start().await?;

    conversation.send(&user(1), "The door code is 4321").await?;

    let sent = notifications.sent::<UnreadMessages>();
    assert_eq!(sent.len(), 1);
    let unread = sent[0].notification();
    assert_eq!(unread.messages.len(), 1);
    assert_eq!(unread.messages[0].body, "");
    assert!(unread.preview_lines().is_empty());
    assert_eq!(
        unread.subject(),
        "1 new message in your conversation with User 1"
    );

    let url = format!("https://chat.test/c/{}", conversation.id);
    assert_eq!(unread.url.as_deref(), Some(url.as_str()));
    let text = sent[0].mail().unwrap().text().unwrap().to_owned();
    assert!(!text.contains("4321"));
    assert!(text.contains(&url));

    Ok(())
}

#[laravel::test(app = create)]
async fn large_groups_are_split_into_several_jobs(_app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group((1..=250).map(user)).start().await?;
    group.mute(&user(250), None).await?;

    let jobs = queue::fake();
    let message = group.send(&user(1), "All hands at noon").await?;
    drop(jobs);

    // 248 people to tell: not the sender, nor the one who muted the group.
    let notifications = notification::fake();
    NotifyUnread::new(group.id, message.id).dispatch().await?;
    notifications.assert_sent_times::<UnreadMessages>(248);
    notifications.assert_not_sent_to::<UnreadMessages>(&to(1));
    notifications.assert_not_sent_to::<UnreadMessages>(&to(250));

    // Running it again finds nobody left to tell.
    NotifyUnread::new(group.id, message.id).dispatch().await?;
    notifications.assert_sent_times::<UnreadMessages>(248);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_long_backlog_is_counted_up_to_the_limit(_app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group([user(1), user(2), user(3)])
        .name("Trip")
        .start()
        .await?;
    let write = |id: i64, count: i64| {
        Message::insert((0..count).map(move |n| {
            row!(Message {
                conversation_id: group.id,
                sender_type: "user",
                sender_id: id.to_string(),
                body: format!("{id}: {n}"),
            })
        }))
    };
    // User 2 wrote all of the newest messages, more than the job loads for
    // everyone, so what they haven't read is further back.
    write(1, 3).await?;
    write(2, 230).await?;

    let jobs = queue::fake();
    let trigger = group.send(&user(3), "Anyone there?").await?;
    drop(jobs);
    trigger.delete_for(&user(2)).await?;

    let notifications = notification::fake();
    NotifyUnread::new(group.id, trigger.id).dispatch().await?;
    notifications.assert_sent_times::<UnreadMessages>(2);
    let sent = notifications.sent::<UnreadMessages>();
    let unread = |id: i64| {
        sent.iter()
            .map(|sent| sent.notification())
            .find(|unread| unread.recipient == user(id))
            .unwrap()
    };

    assert_eq!(unread(1).unread_count, 100);
    assert_eq!(unread(1).subject(), "99+ new messages in Trip");
    assert_eq!(unread(1).messages.len(), 5);
    assert_eq!(unread(1).messages[4].body, "Anyone there?");
    assert_eq!(unread(2).unread_count, 3);
    assert_eq!(
        unread(2).preview_lines(),
        ["User 1: 1: 0", "User 1: 1: 1", "User 1: 1: 2"]
    );

    Ok(())
}
