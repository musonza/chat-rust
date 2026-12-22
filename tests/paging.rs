//! Lists that go on for longer than a page: nothing is skipped or repeated.

mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::broadcast;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use musonza_chat::events::PresenceChanged;
use musonza_chat::presence::{contacts_presence, go_offline, heartbeat};
use musonza_chat::{
    Conversation, ConversationPage, FlaggedPage, InboxOptions, Message, MessagePage, Messageable,
    NewConversation, ParticipantPage, ParticipantRef, inbox,
};
use serde_json::Value;

fn create() -> Application {
    common::configure()
        .with_services(|app| {
            app.instance(HeaderGuard);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .prefix("/chat")
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .group(|route| {
                        musonza_chat::http::routes::<User>(route);
                    });
            });
        })
        .create()
}

const ALICE: User = User { id: 1 };
const MALLORY: User = User { id: 66 };

/// `count` conversations of user 1: some without messages, and some with
/// their latest message at the same moment.
async fn conversations(app: &Application, count: i64) -> laravel::Result<Vec<Conversation>> {
    let mut made = Vec::new();
    for other in 0..count {
        let mut conversation = NewConversation::group([user(1), user(100 + other)])
            .public()
            .start()
            .await?;
        if other % 4 != 0 {
            conversation.send(&user(1), "Hello").await?;
        }
        if other % 3 == 0 {
            app.travel(1.seconds());
        }
        made.push(conversation);
    }
    Ok(made)
}

async fn inbox_in_pages(limit: u64) -> laravel::Result<Vec<i64>> {
    let mut ids = Vec::new();
    let mut before = None;

    loop {
        let options = InboxOptions {
            limit,
            before,
            ..InboxOptions::default()
        };
        let page = inbox(&user(1), options).await?;
        ids.extend(page.iter().map(|entry| entry.conversation.id));
        match page.last() {
            // The cursor goes to a client and back as text.
            Some(last) => before = Some(last.cursor().to_string().parse().unwrap()),
            None => return Ok(ids),
        }
    }
}

#[laravel::test(app = create)]
async fn inbox_pages_add_up_to_the_whole_inbox(app: Application) -> laravel::Result<()> {
    let made = conversations(&app, 14).await?;
    for index in [0, 3, 5, 9] {
        made[index].pin_for(&user(1)).await?;
    }

    let whole: Vec<i64> = inbox(&user(1), InboxOptions::default())
        .await?
        .iter()
        .map(|entry| entry.conversation.id)
        .collect();
    assert_eq!(whole.len(), 14);

    for limit in [1, 2, 3, 4, 5, 14] {
        assert_eq!(inbox_in_pages(limit).await?, whole, "pages of {limit}");
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn a_new_message_between_pages_skips_nothing(app: Application) -> laravel::Result<()> {
    let mut made = conversations(&app, 6).await?;
    let first = InboxOptions {
        limit: 3,
        ..InboxOptions::default()
    };
    let whole = inbox(&user(1), InboxOptions::default()).await?;
    let page = inbox(&user(1), first).await?;
    let last = page.last().unwrap();

    // The last conversation of the page jumps to the top.
    app.travel(5.seconds());
    let bumped = made
        .iter_mut()
        .find(|c| c.id == last.conversation.id)
        .unwrap();
    bumped.send(&user(1), "Again").await?;

    let next = InboxOptions {
        before: Some(last.cursor()),
        ..first
    };
    let next: Vec<i64> = inbox(&user(1), next)
        .await?
        .iter()
        .map(|entry| entry.conversation.id)
        .filter(|id| *id != last.conversation.id)
        .collect();
    let expected: Vec<i64> = whole[3..].iter().map(|e| e.conversation.id).collect();
    assert_eq!(next, expected);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_inbox_route_hands_out_cursors(app: Application) -> laravel::Result<()> {
    conversations(&app, 5).await?;

    let page = app
        .get("/api/chat/conversations?limit=3")
        .acting_as(&ALICE)
        .await;
    page.assert_ok().assert_json_count(3);
    let cursor = page.json()[2]["cursor"].as_str().unwrap().to_owned();

    app.get(format!("/api/chat/conversations?limit=3&before={cursor}"))
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count(2);
    app.get("/api/chat/conversations?before=42")
        .acting_as(&ALICE)
        .await
        .assert_status(422);

    Ok(())
}

#[laravel::test(app = create)]
async fn public_conversations_come_in_pages(app: Application) -> laravel::Result<()> {
    conversations(&app, 9).await?;
    let whole: Vec<i64> = Conversation::public(ConversationPage::latest(50))
        .await?
        .iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(whole.len(), 9);

    let mut ids = Vec::new();
    let mut page = ConversationPage::latest(2);
    loop {
        let listed = Conversation::public(page).await?;
        ids.extend(listed.iter().map(|c| c.id));
        match listed.last() {
            Some(last) => page = ConversationPage::before(last.cursor(), 2),
            None => break,
        }
    }
    assert_eq!(ids, whole);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_moderation_queue_comes_in_pages(_app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group((1..=4).map(user)).start().await?;
    let mut messages = Vec::new();
    for index in 0..7 {
        let message = group.send(&user(1), format!("Message {index}")).await?;
        for who in 2..=(2 + index % 3) {
            message.flag(&user(who), None).await?;
        }
        messages.push(message);
    }

    let whole: Vec<i64> = Message::most_flagged(1, FlaggedPage::first(50))
        .await?
        .iter()
        .map(|flagged| flagged.message.id)
        .collect();
    assert_eq!(whole.len(), 7);

    let mut ids = Vec::new();
    let mut page = FlaggedPage::first(2);
    loop {
        let listed = Message::most_flagged(1, page).await?;
        ids.extend(listed.iter().map(|flagged| flagged.message.id));
        match listed.last() {
            Some(last) => page = FlaggedPage::before(last.cursor(), 2),
            None => break,
        }
    }
    assert_eq!(ids, whole);

    Ok(())
}

#[laravel::test(app = create)]
async fn pins_come_in_pages(app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group([user(1), user(2)]).start().await?;
    let mut messages = Vec::new();
    for index in 0..5 {
        messages.push(group.send(&user(1), format!("Message {index}")).await?);
    }
    // Pinned in an order of their own.
    for index in [3, 0, 4, 1, 2] {
        messages[index].pin(&user(1)).await?;
    }
    // A pin one member can't see doesn't shorten their page.
    messages[1].delete_for(&user(2)).await?;

    let page = group
        .pinned_messages(&user(2), MessagePage::latest(2))
        .await?;
    let ids: Vec<i64> = page.iter().map(|m| m.id).collect();
    assert_eq!(ids, [messages[2].id, messages[4].id]);

    let rest = app
        .get(format!(
            "/api/chat/conversations/{}/pins?limit=2&before={}",
            group.id, ids[1]
        ))
        .acting_as(&User { id: 2 })
        .await;
    rest.assert_ok()
        .assert_json_count(2)
        .assert_json_path("0.id", messages[0].id)
        .assert_json_path("1.id", messages[3].id);

    // The message the page ended with was unpinned: from the top again.
    messages[4].unpin(&user(1)).await?;
    let again = group
        .pinned_messages(&user(2), MessagePage::before(messages[4].id, 2))
        .await?;
    assert_eq!(again[0].id, messages[2].id);

    Ok(())
}

#[laravel::test(app = create)]
async fn large_groups_show_their_first_members(app: Application) -> laravel::Result<()> {
    // User 1 joins last, so isn't among the members shown.
    let group = NewConversation::group((2..=25).chain([1]).map(user))
        .start()
        .await?;
    NewConversation::direct(&user(1), &user(2)).start().await?;
    let base = format!("/api/chat/conversations/{}", group.id);

    app.get(&base)
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count_at("participants", 10)
        .assert_json_path("participants.0.messageable_id", "2")
        .assert_json_path("participant_count", 25)
        .assert_json_path("participant.messageable_id", "1");

    let entries = app
        .get("/api/chat/conversations")
        .acting_as(&ALICE)
        .await
        .json();
    for entry in entries.as_array().unwrap() {
        let shown = entry["participants"].as_array().unwrap().len();
        let expected = if entry["conversation"]["id"] == group.id {
            (10, 25)
        } else {
            (2, 2)
        };
        assert_eq!(
            (shown, entry["participant_count"].as_i64().unwrap()),
            expected
        );
    }

    let mut ids: Vec<String> = Vec::new();
    let mut after = 0;
    loop {
        let page = app
            .get(format!("{base}/participants?limit=10&after={after}"))
            .acting_as(&ALICE)
            .await
            .json();
        let page = page.as_array().unwrap();
        ids.extend(
            page.iter()
                .map(|p| p["messageable_id"].as_str().unwrap().to_owned()),
        );
        match page.last() {
            Some(last) => after = last["id"].as_i64().unwrap(),
            None => break,
        }
    }
    let everyone: Vec<String> = (2..=25).chain([1]).map(|id: i64| id.to_string()).collect();
    assert_eq!(ids, everyone);

    app.get(format!("{base}/participants"))
        .acting_as(&MALLORY)
        .await
        .assert_not_found();

    assert_eq!(group.participant_count().await?, 25);
    let first = group.participants_page(ParticipantPage::first(3)).await?;
    let next = group
        .participants_page(ParticipantPage::after(first[2].id, 1))
        .await?;
    assert_eq!(next[0].messageable_id, "5");

    Ok(())
}

#[laravel::test(app = create)]
async fn presence_lists_stop_at_the_limit(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group((1..=6).map(user)).start().await?;
    heartbeat(&user(5)).await?;
    app.travel(61.seconds());
    heartbeat(&user(4)).await?;

    let ids = |list: Vec<musonza_chat::PresenceStatus>| -> Vec<ParticipantRef> {
        list.into_iter().map(|status| status.participant).collect()
    };
    let refs = |ids: &[i64]| -> Vec<ParticipantRef> {
        ids.iter().map(|id| user(*id).participant_ref()).collect()
    };
    assert_eq!(ids(contacts_presence(&user(1), 1).await?), refs(&[4]));
    assert_eq!(ids(contacts_presence(&user(1), 3).await?), refs(&[4, 5, 2]));
    assert_eq!(contacts_presence(&user(1), 100).await?.len(), 5);

    let members = app
        .get(format!(
            "/api/chat/conversations/{}/presence?limit=3",
            group.id
        ))
        .acting_as(&ALICE)
        .await
        .json();
    let members: Vec<&Value> = members
        .as_array()
        .unwrap()
        .iter()
        .map(|status| &status["participant"]["id"])
        .collect();
    assert_eq!(members, ["4", "5", "1"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn presence_in_many_conversations_is_published_by_a_job(
    _app: Application,
) -> laravel::Result<()> {
    for other in 0..101 {
        NewConversation::direct(&user(1), &user(100 + other))
            .start()
            .await?;
    }

    // Without a worker nothing is published yet.
    let broadcasts = broadcast::fake();
    let jobs = queue::fake();
    heartbeat(&user(1)).await?;
    broadcasts.assert_not_broadcasted::<PresenceChanged>();
    // Someone in few conversations doesn't wait for one.
    heartbeat(&user(100)).await?;
    broadcasts.assert_broadcasted_times::<PresenceChanged>(1);
    drop(jobs);

    // The tests' queue runs jobs at once: every conversation hears it.
    go_offline(&user(1)).await?;
    broadcasts.assert_broadcasted_times::<PresenceChanged>(2);
    broadcasts.assert_broadcasted_where::<PresenceChanged>(|b| b.channels.len() == 101);

    Ok(())
}
