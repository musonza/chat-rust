//! `chat:clean-up-participants` and `participants::anonymize`.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::user;
use laravel::event;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use musonza_chat::events::ParticipantsLeft;
use musonza_chat::participants::{ANONYMIZED_KIND, anonymize};
use musonza_chat::{
    Conversation, EngineQuery, Mention, Message, MessageDeletion, MessageDocument, MessageFlag,
    MessagePage, MessagePin, MessageSearchEngine, NewConversation, OutgoingMessage, Participant,
    ParticipantId, ParticipantRef, Presence, Reaction, RegistersMessageSearchEngine,
    RegistersParticipantKinds, RegistersUnreadNotifier, Resolved, UnreadMessages,
};
use serde_json::json;

/// An app whose users 100 and up, and all contacts, are deleted when a test
/// says so.
fn app_where(gone: &'static AtomicBool, down: &'static AtomicBool) -> ApplicationBuilder {
    let directory = move |ids: Vec<ParticipantId>| async move {
        let left = gone.load(Ordering::SeqCst);
        Ok(ids
            .into_iter()
            .filter(|id| !left || id.parse::<i64>().is_ok_and(|id| id < 100))
            .map(|id| {
                let details = json!({ "name": format!("Person {id}") });
                (id, details)
            })
            .collect::<Resolved>())
    };

    common::configure().with_services(move |app| {
        app.chat_participants().kind("user", directory).kind(
            "contact",
            move |ids: Vec<ParticipantId>| async move {
                if down.load(Ordering::SeqCst) {
                    return Err(laravel::abort_with(500, "the directory is down"));
                }
                directory(ids).await
            },
        );
    })
}

/// Defines an app function with switches of its own, since tests run at the
/// same time.
macro_rules! app {
    ($name:ident, $gone:ident, $down:ident) => {
        static $gone: AtomicBool = AtomicBool::new(false);
        static $down: AtomicBool = AtomicBool::new(false);

        fn $name() -> Application {
            app_where(&$gone, &$down).create()
        }
    };
}

fn contact(id: &str) -> ParticipantRef {
    ParticipantRef::new("contact", id)
}

async fn members_of(conversation: &Conversation) -> laravel::Result<Vec<ParticipantRef>> {
    let members = conversation.participants().await?;
    Ok(members.iter().map(Participant::who).collect())
}

/// Every row of every table that says who did something, one per line.
async fn everything_stored() -> laravel::Result<String> {
    let mut lines = Vec::new();
    macro_rules! add {
        ($($model:ident)*) => {$(
            for row in $model::query().order_by($model::id).get().await? {
                lines.push(format!("{row:?}"));
            }
        )*};
    }
    add!(Conversation Participant Message Reaction MessageDeletion MessageFlag MessagePin Mention Presence);

    Ok(lines.join("\n"))
}

app!(removing, REMOVING_GONE, REMOVING_DOWN);

#[laravel::test(app = removing)]
async fn removes_them_from_groups_only(app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(100), contact("c_1")])
        .start()
        .await?;
    let other = NewConversation::group([user(2), user(100)]).start().await?;
    let direct = NewConversation::direct(&user(1), &user(100))
        .start()
        .await?;
    let only_direct = NewConversation::direct(&user(1), &user(101))
        .start()
        .await?;
    let message = team.send(&user(100), "Hello").await?;

    app.command("chat:clean-up-participants --remove --force")
        .await
        .assert_successful()
        .assert_error_output_contains("Not found: 0.")
        .assert_error_output_contains("Nobody to clean up.");

    REMOVING_GONE.store(true, Ordering::SeqCst);
    let events = event::fake();

    app.command("chat:clean-up-participants --remove")
        .expects_confirmation("Remove 2 from their groups?", true)
        .await
        .assert_successful()
        .assert_output_contains("Person 100")
        .assert_output_missing("Person 101")
        .assert_error_output_contains("Not found: 3.")
        .assert_error_output_contains("which keep both people: 1.")
        .assert_error_output_contains("Removed from their groups: 2.");

    assert_eq!(members_of(&team).await?, [user(1)]);
    assert_eq!(members_of(&other).await?, [user(2)]);
    assert_eq!(members_of(&direct).await?.len(), 2);
    assert_eq!(members_of(&only_direct).await?.len(), 2);
    assert_eq!(Message::find_or_fail(message.id).await?.sender(), user(100));
    events.assert_dispatched_where::<ParticipantsLeft>(|left| {
        left.conversation_id == team.id && left.participants.len() == 2
    });

    // Those only in direct conversations don't come up again.
    app.command("chat:clean-up-participants --remove --force --max 0")
        .await
        .assert_successful()
        .assert_error_output_contains("Nobody to clean up.");

    Ok(())
}

app!(anonymizing, ANONYMIZING_GONE, ANONYMIZING_DOWN);

#[laravel::test(app = anonymizing)]
async fn anonymizing_leaves_no_trace_of_who_it_was(app: Application) -> laravel::Result<()> {
    let bob = user(100);
    let carol = contact("c_1");
    let mut team = NewConversation::group([user(1), bob.clone(), carol.clone()])
        .start()
        .await?;
    let mut direct = NewConversation::direct(&user(1), &bob).start().await?;
    let both_gone = NewConversation::direct(&bob, &carol).start().await?;
    let mut notes = NewConversation::direct(&bob, &bob).start().await?;

    let from_alice = team
        .send(&user(1), OutgoingMessage::text("Lunch?").mention(&bob))
        .await?;
    let from_bob = team.send(&bob, "Noodles").await?;
    from_bob.save_to_notes(&user(1)).await?;
    from_alice.save_to_notes(&bob).await?;
    from_alice.react(&bob, "👍").await?;
    from_alice.flag(&bob, Some("rude")).await?;
    from_alice.delete_for(&carol).await?;
    from_bob.pin(&bob).await?;
    direct.send(&bob, "Hi").await?;
    notes.send(&bob, "Buy milk").await?;
    musonza_chat::presence::heartbeat(&bob).await?;
    musonza_chat::presence::heartbeat(&user(1)).await?;
    Participant::query()
        .filter(Participant::of(&bob))
        .update()
        .settings(Some(json!({ "nickname": "Person 100" })))
        .await?;

    let before = everything_stored().await?;
    for trace in ["\"100\"", "user:100", "contact", "c_1", "Person 100"] {
        assert!(before.contains(trace), "{trace} in {before}");
    }
    let count = before.lines().count();

    ANONYMIZING_GONE.store(true, Ordering::SeqCst);
    app.command("chat:clean-up-participants --anonymize")
        .expects_confirmation("Anonymize 2 for good?", true)
        .await
        .assert_successful()
        .assert_error_output_contains("Anonymized: 2.");

    let after = everything_stored().await?;
    for trace in ["\"100\"", "user:100", "contact", "c_1", "Person 100"] {
        assert!(!after.contains(trace), "{trace} in {after}");
    }
    // Only when Bob was last seen is gone.
    assert_eq!(after.lines().count(), count - 1);
    assert_eq!(Presence::query().count().await?, 1);
    assert!(after.contains("Person 1"));

    // One id each, the same everywhere.
    let members = members_of(&team).await?;
    assert_eq!(members[0], user(1));
    let (bob, carol) = (&members[1], &members[2]);
    assert_eq!(bob.kind, ANONYMIZED_KIND);
    assert_ne!(bob, carol);
    assert_eq!(Message::find_or_fail(from_bob.id).await?.sender(), *bob);
    let flag = MessageFlag::query().first_or_fail().await?;
    assert_eq!(flag.reason.as_deref(), Some("rude"));

    // The direct conversations are still found, and still work.
    let found = Conversation::between(&user(1), bob).await?.expect("found");
    assert_eq!(found.id, direct.id);
    assert_eq!(
        Conversation::between(bob, carol).await?.map(|c| c.id),
        Some(both_gone.id)
    );
    assert_eq!(
        Conversation::between(bob, bob).await?.map(|c| c.id),
        Some(notes.id)
    );
    direct.send(&user(1), "Still there?").await?;
    let page = direct
        .messages_for(&user(1), MessagePage::latest(5))
        .await?;
    assert!(page[1].is_from(bob));
    let mine = Conversation::between(&user(1), &user(1)).await?.unwrap();
    let copies = mine.messages_for(&user(1), MessagePage::latest(5)).await?;
    assert_eq!(copies[0].saved_from.as_ref().unwrap().sender(), *bob);

    // Neither command finds them again.
    app.command("chat:missing-participants")
        .await
        .assert_successful()
        .assert_error_output_contains("Not found: 0.")
        .assert_error_output_missing("Not checked");

    Ok(())
}

app!(careful, CAREFUL_GONE, CAREFUL_DOWN);

#[laravel::test(app = careful)]
async fn changes_nothing_unless_told_to(app: Application) -> laravel::Result<()> {
    NewConversation::group([user(1), user(100), user(101), user(102), contact("c_1")])
        .start()
        .await?;
    CAREFUL_GONE.store(true, Ordering::SeqCst);
    let before = everything_stored().await?;

    // One of the two has to be chosen.
    for options in ["", " --remove --anonymize"] {
        app.command(&format!("chat:clean-up-participants{options}"))
            .await
            .assert_exit_code(2);
    }
    for options in ["--remove", "--anonymize"] {
        // Nobody there to answer.
        app.command(&format!("chat:clean-up-participants {options}"))
            .await
            .assert_exit_code(1)
            .assert_error_output_contains("Nothing was changed.");
        app.command(&format!(
            "chat:clean-up-participants {options} --force --max 3"
        ))
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("4 is more than --max 3, so nothing was changed.");
    }
    app.command("chat:clean-up-participants --anonymize")
        .expects_confirmation("Anonymize 4 for good?", false)
        .await
        .assert_exit_code(1);
    assert_eq!(everything_stored().await?, before);

    // While a resolver is down, nobody it was asked about is touched.
    CAREFUL_DOWN.store(true, Ordering::SeqCst);
    app.command("chat:clean-up-participants --anonymise --force")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("The resolver for `contact` failed")
        .assert_error_output_contains("Anonymized: 3.");
    let after = everything_stored().await?;
    assert!(after.contains("\"c_1\""));
    // Whole ids, since a random one can start with 10 too.
    for gone in ["\"100\"", "\"101\"", "\"102\""] {
        assert!(!after.contains(gone));
    }

    // Other kinds are left alone.
    CAREFUL_DOWN.store(false, Ordering::SeqCst);
    app.command("chat:clean-up-participants --remove --force --kind user")
        .await
        .assert_successful()
        .assert_error_output_contains("Nobody to clean up.");

    Ok(())
}

#[laravel::test(app = common::create)]
async fn anonymizes_people_who_left_and_many_rows(_app: Application) -> laravel::Result<()> {
    // More of everything than one page holds.
    let mut team = NewConversation::group([user(1), user(100)]).start().await?;
    let first = team.send(&user(100), "One").await?;
    Message::insert((0..1_100).map(|n| {
        laravel::model::row!(Message {
            conversation_id: team.id,
            sender_type: "user",
            sender_id: if n % 10 == 0 { "1" } else { "100" },
            body: "More",
        })
    }))
    .await?;
    let messages = Message::query().count().await?;
    for n in 0..520 {
        first.react(&user(100), &format!("r{n}")).await?;
    }
    team.remove_participants(&[user(100)]).await?;

    // Ids that differ only in case are different people.
    team.add_participants(&[contact("abc"), contact("ABC")])
        .await?;
    anonymize(&[user(100), user(100), contact("abc")]).await?;

    let stored = everything_stored().await?;
    assert!(!stored.contains("\"100\""));
    assert!(!stored.contains("\"abc\""));
    assert!(stored.contains("\"ABC\""));
    let sender = Message::find_or_fail(first.id).await?;
    let by_them = Message::query()
        .filter(Message::sender_id.eq(sender.sender_id.as_str()))
        .count()
        .await?;
    assert_eq!(by_them, messages - 110);

    // Again changes nothing: they are nobody already.
    let members = members_of(&team).await?;
    anonymize(&members[1..2]).await?;
    anonymize(&[]).await?;
    let who = members[1..].iter().find(|who| who.kind == ANONYMIZED_KIND);
    anonymize(&[who.expect("anonymized").clone()]).await?;
    assert!(members_of(&team).await?.contains(who.unwrap()));

    Ok(())
}

/// Remembers who sent each message it was given.
#[derive(Clone, Default)]
struct Senders(Arc<Mutex<Vec<(i64, ParticipantRef)>>>);

impl MessageSearchEngine for Senders {
    async fn search(&self, _query: &EngineQuery) -> laravel::Result<Vec<i64>> {
        Ok(Vec::new())
    }

    async fn index(&self, messages: &[MessageDocument]) -> laravel::Result<()> {
        let sent = messages.iter().map(|m| (m.id, m.sender.clone()));
        self.0.lock().unwrap().extend(sent);
        Ok(())
    }

    async fn remove(&self, _ids: &[i64]) -> laravel::Result<()> {
        Ok(())
    }
}

static SENDERS: std::sync::LazyLock<Senders> = std::sync::LazyLock::new(Senders::default);
static NOTIFIED: Mutex<Vec<ParticipantRef>> = Mutex::new(Vec::new());

fn with_engine_and_notifier() -> Application {
    common::configure()
        .with_services(|app| {
            app.chat_search_engine(SENDERS.clone());
            app.chat_notify_unread(|unread: UnreadMessages| async move {
                NOTIFIED.lock().unwrap().push(unread.recipient);
                Ok(())
            });
        })
        .create()
}

#[laravel::test(app = with_engine_and_notifier)]
async fn search_engines_and_notifiers_follow(_app: Application) -> laravel::Result<()> {
    let mut team = NewConversation::group([user(1), user(2), user(100)])
        .start()
        .await?;
    let message = team.send(&user(100), "Hello").await?;
    assert_eq!(
        SENDERS.0.lock().unwrap().last(),
        Some(&(message.id, user(100)))
    );

    anonymize(&[user(100)]).await?;
    let sender = Message::find_or_fail(message.id).await?.sender();
    assert_eq!(sender.kind, ANONYMIZED_KIND);
    assert_eq!(
        SENDERS.0.lock().unwrap().last(),
        Some(&(message.id, sender))
    );

    NOTIFIED.lock().unwrap().clear();
    team.send(&user(1), "Anyone?").await?;
    assert_eq!(*NOTIFIED.lock().unwrap(), [user(2)]);

    Ok(())
}
