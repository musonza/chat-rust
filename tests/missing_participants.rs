mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::user;
use laravel::testing::prelude::*;
use musonza_chat::participants::{accept_if, cached, fail_open};
use musonza_chat::{
    Bot, BotTurn, NewConversation, OutgoingMessage, Participant, ParticipantId, ParticipantRef,
    RegistersBots, RegistersParticipantKinds, Resolved,
};
use serde_json::{Value, json};

struct Helper;

impl Bot for Helper {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", "helper")
    }

    async fn reply(&self, _turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        Ok(None)
    }
}

/// An app whose people leave, or whose directory goes down, when a test
/// says so: users 100 and up, and everyone of the other kinds.
fn app_where(gone: &'static AtomicBool, down: &'static AtomicBool) -> Application {
    let directory = move |ids: Vec<ParticipantId>| async move {
        if down.load(Ordering::SeqCst) {
            return Err(laravel::abort_with(500, "the directory is down"));
        }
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

    common::configure()
        .with_services(move |app| {
            app.chat_bots().add(Helper);
            app.chat_participants()
                .kind("user", directory)
                .kind(
                    "contact",
                    fail_open(cached(Duration::from_secs(3_600), directory)),
                )
                .kind("phone", accept_if(|_: &ParticipantId| true));
        })
        .create()
}

/// Defines an app function with switches of its own, since tests run at the
/// same time.
macro_rules! app {
    ($name:ident, $gone:ident, $down:ident) => {
        static $gone: AtomicBool = AtomicBool::new(false);
        static $down: AtomicBool = AtomicBool::new(false);

        fn $name() -> Application {
            app_where(&$gone, &$down)
        }
    };
}

fn contact(id: &str) -> ParticipantRef {
    ParticipantRef::new("contact", id)
}

fn json_of(output: &str) -> Value {
    serde_json::from_str(output).expect("JSON on stdout")
}

app!(leaving, LEAVING_GONE, LEAVING_DOWN);

#[laravel::test(app = leaving)]
async fn lists_who_the_resolvers_no_longer_find(app: Application) -> laravel::Result<()> {
    NewConversation::group([
        user(1),
        user(100),
        contact("c_1"),
        ParticipantRef::new("phone", "+15550100"),
        ParticipantRef::new("bot", "helper"),
    ])
    .start()
    .await?;
    NewConversation::group([user(1), user(100)]).start().await?;

    app.command("chat:missing-participants --json")
        .await
        .assert_successful()
        .assert_output_contains("[]")
        .assert_error_output_contains("Participants checked: 4. Not found: 0.");

    LEAVING_GONE.store(true, Ordering::SeqCst);
    let before = Participant::query().order_by(Participant::id).get().await?;

    // The contact is still in the cache, but the command asks past it.
    let result = app.command("chat:missing-participants --json").await;
    result
        .assert_successful()
        .assert_error_output_contains("Participants checked: 4. Not found: 2.")
        .assert_error_output_missing("Not checked");
    assert_eq!(
        json_of(result.output()),
        json!([
            { "kind": "contact", "id": "c_1", "conversations": 1, "meta": { "name": "Person c_1" } },
            { "kind": "user", "id": "100", "conversations": 2, "meta": { "name": "Person 100" } },
        ])
    );

    app.command("chat:missing-participants --kind user")
        .await
        .assert_successful()
        .assert_output_contains("Person 100")
        .assert_output_missing("c_1")
        .assert_error_output_contains("Participants checked: 2. Not found: 1.");

    // Nobody was removed or changed.
    let after = Participant::query().order_by(Participant::id).get().await?;
    assert_eq!(json!(after), json!(before));

    Ok(())
}

app!(paging, PAGING_GONE, PAGING_DOWN);

#[laravel::test(app = paging)]
async fn pages_reach_everyone_once(app: Application) -> laravel::Result<()> {
    // Ids whose order differs between databases and from Rust's.
    let ids = ["a", "A", "b", "B", "é", "e", "_", "10", "9", "Z"];
    NewConversation::group(ids.map(contact)).start().await?;
    NewConversation::group(ids.map(contact)).start().await?;
    PAGING_GONE.store(true, Ordering::SeqCst);

    for size in [1, 3, 5, 1_000] {
        let result = app
            .command(&format!(
                "chat:missing-participants --json --batch-size {size}"
            ))
            .await;
        result
            .assert_successful()
            .assert_error_output_contains("Participants checked: 10. Not found: 8.");
        let mut listed: Vec<String> = json_of(result.output())
            .as_array()
            .unwrap()
            .iter()
            .map(|who| {
                assert_eq!(who["conversations"], 2);
                who["id"].as_str().unwrap().to_owned()
            })
            .collect();
        listed.sort();
        assert_eq!(listed, ["A", "B", "Z", "_", "a", "b", "e", "é"]);
    }

    for size in [0, 1_001] {
        app.command(&format!("chat:missing-participants --batch-size {size}"))
            .await
            .assert_exit_code(2);
    }

    Ok(())
}

app!(failing, FAILING_GONE, FAILING_DOWN);

#[laravel::test(app = failing)]
async fn a_failing_resolver_makes_nobody_missing(app: Application) -> laravel::Result<()> {
    NewConversation::group([user(1), contact("c_1")])
        .start()
        .await?;
    FAILING_DOWN.store(true, Ordering::SeqCst);

    let result = app.command("chat:missing-participants --json").await;
    result
        .assert_exit_code(1)
        .assert_error_output_contains("The resolver for `user` failed")
        .assert_error_output_contains("The resolver for `contact` failed");
    assert_eq!(json_of(result.output()), json!([]));

    Ok(())
}

app!(unregistered, UNREGISTERED_GONE, UNREGISTERED_DOWN);

#[laravel::test(app = unregistered)]
async fn kinds_without_a_resolver_are_not_called_missing(app: Application) -> laravel::Result<()> {
    NewConversation::group([user(1), contact("c_1")])
        .start()
        .await?;
    // A kind the app dropped after people of it had joined.
    Participant::query()
        .filter(Participant::of(&contact("c_1")))
        .update()
        .messageable_type("slack")
        .await?;

    let result = app.command("chat:missing-participants --json").await;
    result
        .assert_successful()
        .assert_error_output_contains("Not checked: 1 of kind `slack`, which has no resolver.")
        .assert_error_output_contains("Participants checked: 1. Not found: 0.");
    assert_eq!(json_of(result.output()), json!([]));

    Ok(())
}

#[laravel::test(app = common::create)]
async fn without_resolvers_there_is_nothing_to_check(app: Application) -> laravel::Result<()> {
    app.command("chat:missing-participants")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("No participant resolvers are registered");

    Ok(())
}
