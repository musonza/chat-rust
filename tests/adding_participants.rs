//! Which participants a user may add through the routes, and how requests
//! name participants of another kind than the user's.

mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::foundation::ApplicationBuilder;
use laravel::http::client::Attachment as Upload;
use laravel::storage;
use laravel::testing::prelude::*;
use musonza_chat::participants::{accept_if, by_anyone, check_addable};
use musonza_chat::{
    ChatError, NewConversation, ParticipantId, ParticipantKinds, ParticipantRef,
    RegistersParticipantKinds, Resolved,
};
use serde_json::{Value, json};

fn configure(kinds: fn(&mut ParticipantKinds)) -> ApplicationBuilder {
    common::configure()
        .with_services(move |app| {
            app.instance(HeaderGuard);
            kinds(app.chat_participants());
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
}

/// Contacts are named `<owner>_<name>`, so contact `1_ada` is user 1's.
async fn contacts(ids: Vec<ParticipantId>) -> laravel::Result<Resolved> {
    Ok(ids
        .into_iter()
        .filter(|id| !id.as_str().ends_with("_gone"))
        .map(|id| {
            let details = json!({ "name": format!("Contact {id}") });
            (id, details)
        })
        .collect())
}

/// Contacts belong to users, phones are open to all, the rule for `crm`
/// fails, and teams have no rule.
fn kinds(kinds: &mut ParticipantKinds) {
    kinds
        .kind("user", accept_if(|_: &ParticipantId| true))
        .kind("contact", contacts)
        .kind("phone", accept_if(|_: &ParticipantId| true))
        .kind("team", accept_if(|_: &ParticipantId| true))
        .kind("crm", accept_if(|_: &ParticipantId| true))
        .addable(
            "contact",
            |me: ParticipantRef, ids: Vec<ParticipantId>| async move {
                let own = format!("{}_", me.id);
                Ok(ids
                    .into_iter()
                    .filter(|id| id.as_str().starts_with(&own))
                    .collect())
            },
        )
        .addable("phone", by_anyone())
        .addable("crm", |_: ParticipantRef, _: Vec<ParticipantId>| async {
            Err::<Vec<ParticipantId>, _>(laravel::abort_with(503, "the CRM is down"))
        });
}

fn create() -> Application {
    configure(kinds).create()
}

/// Kinds with a rule for the users' own kind.
fn with_a_user_rule() -> Application {
    configure(|kinds| {
        kinds.addable(
            "user",
            |me: ParticipantRef, ids: Vec<ParticipantId>| async move {
                // The user themselves is never asked about.
                assert!(!ids.contains(&me.id));
                Ok(ids.into_iter().filter(|id| *id != "9").collect())
            },
        );
    })
    .create()
}

/// No resolvers and no rules.
fn without_kinds() -> Application {
    configure(|_| {}).create()
}

fn members(body: &Value) -> Vec<String> {
    body["participants"]
        .as_array()
        .expect("participants")
        .iter()
        .map(|p| {
            format!(
                "{}:{}",
                p["messageable_type"].as_str().unwrap(),
                p["messageable_id"].as_str().unwrap()
            )
        })
        .collect()
}

#[laravel::test(app = create)]
async fn a_user_starts_a_direct_conversation_with_a_contact(app: Application) {
    let request = json!({
        "participant_ids": [{ "kind": "contact", "id": "1_ada" }],
        "direct": true,
    });

    let started = app
        .post("/api/chat/conversations")
        .header("X-User", "1")
        .json(request.clone())
        .await;
    started.assert_created();
    let body: Value = started.json();
    assert_eq!(members(&body), ["user:1", "contact:1_ada"]);
    assert_eq!(body["participants"][1]["details"]["name"], "Contact 1_ada");

    // Asking again gives the same conversation.
    let again = app
        .post("/api/chat/conversations")
        .header("X-User", "1")
        .json(request)
        .await;
    again.assert_ok();
    assert_eq!(again.json()["id"], body["id"]);
}

#[laravel::test(app = create)]
async fn groups_mix_kinds(app: Application) {
    let started = app
        .post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({
            "participant_ids": [2, "3", { "kind": "user", "id": 4 }, { "kind": "phone", "id": "+263" }],
        }))
        .await;
    started.assert_created();
    let body: Value = started.json();
    let mut found = members(&body);
    found.sort();
    assert_eq!(
        found,
        ["phone:+263", "user:1", "user:2", "user:3", "user:4"]
    );

    let added = app
        .post(format!(
            "/api/chat/conversations/{}/participants",
            body["id"]
        ))
        .header("X-User", "1")
        .json(json!({ "participant_ids": [{ "kind": "contact", "id": "1_ada" }] }))
        .await;
    added.assert_ok();
    assert!(members(&added.json()).contains(&"contact:1_ada".to_owned()));
}

#[laravel::test(app = create)]
async fn users_cannot_add_what_the_rules_leave_out(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;

    // Someone else's contact, one that doesn't exist, a kind without a rule
    // and one nobody has heard of all get the same answer.
    for (kind, id) in [
        ("contact", "2_bob"),
        ("contact", "2_gone"),
        ("team", "7"),
        ("nonsense", "7"),
    ] {
        let named = json!([{ "kind": "phone", "id": "+263" }, { "kind": kind, "id": id }]);
        let expected = format!("You can't add `{kind}:{id}` to a conversation.");

        let group_request = app
            .post("/api/chat/conversations")
            .header("X-User", "1")
            .json(json!({ "participant_ids": named }))
            .await;
        group_request.assert_forbidden();
        assert_eq!(group_request.json()["message"], expected);

        app.post("/api/chat/conversations")
            .header("X-User", "1")
            .json(json!({ "participant_ids": [{ "kind": kind, "id": id }], "direct": true }))
            .await
            .assert_forbidden();
        app.post(format!("/api/chat/conversations/{}/participants", group.id))
            .header("X-User", "1")
            .json(json!({ "participant_ids": named }))
            .await
            .assert_forbidden();
    }

    assert_eq!(group.participants().await?.len(), 2);

    // The rule allows this one, but the resolver doesn't find it.
    app.post(format!("/api/chat/conversations/{}/participants", group.id))
        .header("X-User", "1")
        .json(json!({ "participant_ids": [{ "kind": "contact", "id": "1_gone" }] }))
        .await
        .assert_unprocessable();

    // A rule that fails adds nobody.
    app.post(format!("/api/chat/conversations/{}/participants", group.id))
        .header("X-User", "1")
        .json(json!({ "participant_ids": [{ "kind": "crm", "id": "7" }] }))
        .await
        .assert_status(503);
    assert_eq!(group.participants().await?.len(), 2);

    Ok(())
}

#[laravel::test(app = without_kinds)]
async fn without_rules_only_the_users_own_kind_can_be_added(app: Application) {
    app.post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({ "participant_ids": [2] }))
        .await
        .assert_created();
    app.post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({ "participant_ids": [{ "kind": "contact", "id": "1_ada" }] }))
        .await
        .assert_forbidden();
}

#[laravel::test(app = with_a_user_rule)]
async fn a_rule_can_limit_the_users_own_kind(app: Application) -> laravel::Result<()> {
    app.post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({ "participant_ids": [1, 2] }))
        .await
        .assert_created();
    app.post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({ "participant_ids": [1], "direct": true }))
        .await
        .assert_created();
    app.post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({ "participant_ids": [9], "direct": true }))
        .await
        .assert_forbidden();

    // A conversation that already exists can still be opened.
    NewConversation::direct(&user(1), &user(9)).start().await?;
    app.post("/api/chat/conversations")
        .header("X-User", "1")
        .json(json!({ "participant_ids": [9], "direct": true }))
        .await
        .assert_ok();

    // The same check, for handlers of the app's own.
    check_addable(&user(1), &[user(2)]).await?;
    let error = check_addable(&user(1), &[user(2), user(9)])
        .await
        .expect_err("refused");
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAllowedToAddParticipant(who)) if who == "user:9"
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn malformed_participants_are_refused(app: Application) {
    for bad in [
        json!({ "id": "1_ada" }),
        json!({ "kind": "contact" }),
        json!({ "kind": "", "id": "1_ada" }),
        json!({ "kind": 5, "id": "1_ada" }),
        json!({ "kind": "contact", "id": { "a": 1 } }),
        json!(1.5),
        json!(null),
        json!([1]),
    ] {
        app.post("/api/chat/conversations")
            .header("X-User", "1")
            .json(json!({ "participant_ids": [bad] }))
            .await
            .assert_unprocessable();
    }
}

#[laravel::test(app = create)]
async fn members_of_any_kind_can_be_changed_and_mentioned(app: Application) -> laravel::Result<()> {
    // User 7 and contact 7 are different members with the same id.
    let contact = ParticipantRef::new("contact", "7");
    storage::fake("local")?;
    let group = NewConversation::group([user(1), user(7), contact])
        .created_by(&user(1))
        .start()
        .await?;
    let base = format!("/api/chat/conversations/{}", group.id);

    let sent = app
        .post(format!("{base}/messages"))
        .header("X-User", "1")
        .json(json!({ "body": "hi", "mentions": [{ "kind": "contact", "id": 7 }] }))
        .await;
    sent.assert_created();
    assert_eq!(
        sent.json()["mentions"],
        json!([{ "kind": "contact", "id": "7" }])
    );

    // The same in a form, where the fields of a participant are nested.
    let sent = app
        .post(format!("{base}/messages"))
        .header("X-User", "1")
        .form([
            ("body", "a file"),
            ("mentions[0][kind]", "contact"),
            ("mentions[0][id]", "7"),
            ("mentions[1]", "7"),
        ])
        .attach("files[]", Upload::from_data(b"hello".to_vec(), "notes.txt"))
        .await;
    sent.assert_created();
    assert_eq!(
        sent.json()["mentions"],
        json!([{ "kind": "contact", "id": "7" }, { "kind": "user", "id": "7" }])
    );

    let changed = app
        .put(format!("{base}/participants/7/role?kind=contact"))
        .header("X-User", "1")
        .json(json!({ "role": "admin" }))
        .await;
    changed.assert_ok();
    assert_eq!(changed.json()["messageable_type"], "contact");
    let plain = group.participation(&user(7)).await?.expect("a member");
    assert!(!plain.is_admin());

    // Members of another kind leave by the same rules as everyone else.
    app.delete(format!("{base}/participants/7?kind=contact"))
        .header("X-User", "1")
        .await
        .assert_forbidden();

    Ok(())
}

fn admins_remove() -> Application {
    configure(kinds)
        .with_env("CHAT_MEMBER_REMOVAL", "admins")
        .create()
}

#[laravel::test(app = admins_remove)]
async fn admins_remove_members_of_any_kind(app: Application) -> laravel::Result<()> {
    let contact = ParticipantRef::new("contact", "7");
    let group = NewConversation::group([user(1), user(7), contact.clone()])
        .created_by(&user(1))
        .start()
        .await?;

    app.delete(format!(
        "/api/chat/conversations/{}/participants/7?kind=contact",
        group.id
    ))
    .header("X-User", "1")
    .await
    .assert_no_content();

    assert!(group.participation(&contact).await?.is_none());
    assert!(group.participation(&user(7)).await?.is_some());

    Ok(())
}
