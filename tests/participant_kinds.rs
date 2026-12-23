mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::testing::prelude::*;
use musonza_chat::participants::{
    RefreshParticipantMeta, ResolveFuture, accept_if, cached, check, fail_open, refresh_meta,
    refresh_stale_meta,
};
use musonza_chat::{
    Bot, BotTurn, ChatError, Conversation, NewConversation, OutgoingMessage, Participant,
    ParticipantId, ParticipantRef, ParticipantResolver, RegistersBots, RegistersParticipantKinds,
    Resolved, inbox, participant_details,
};
use serde_json::json;

/// Users 1 to 3 exist, with names.
async fn known_users(ids: Vec<ParticipantId>) -> laravel::Result<Resolved> {
    Ok(ids
        .into_iter()
        .filter_map(|id| {
            let name = match id.parse::<i64>().ok()? {
                1 => "Alice",
                2 => "Bob",
                3 => "Carol",
                _ => return None,
            };
            Some((id, json!({ "name": name })))
        })
        .collect())
}

/// A resolver written as a type, as a bigger app might: CRM contacts
/// whose ids start with `c_`.
struct Contacts;

impl ParticipantResolver for Contacts {
    fn resolve<'a>(&'a self, kind: &'a str, ids: &'a [ParticipantId]) -> ResolveFuture<'a> {
        Box::pin(async move {
            assert_eq!(kind, "contact");
            Ok(ids
                .iter()
                .filter(|id| id.as_str().starts_with("c_"))
                .map(|id| (id.clone(), json!({ "name": format!("Contact {id}") })))
                .collect())
        })
    }
}

async fn down(_ids: Vec<ParticipantId>) -> laravel::Result<Resolved> {
    Err(laravel::abort_with(500, "the directory is down"))
}

struct Helper;

impl Bot for Helper {
    fn participant(&self) -> ParticipantRef {
        ParticipantRef::new("bot", "helper")
    }

    async fn reply(&self, _turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        Ok(None)
    }
}

fn configure() -> laravel::foundation::ApplicationBuilder {
    common::configure()
        .with_services(|app| {
            app.instance(HeaderGuard);
            app.chat_bots().add(Helper);
            app.chat_participants()
                .kind("user", known_users)
                .kind("contact", Contacts)
                .kind(
                    "phone",
                    accept_if(|id: &ParticipantId| {
                        id.as_str().starts_with('+')
                            && id.as_str()[1..].bytes().all(|b| b.is_ascii_digit())
                    }),
                )
                .kind("ldap", down)
                .kind("sso", fail_open(down));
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

fn create() -> Application {
    configure().create()
}

fn without_meta() -> Application {
    configure()
        .with_env("CHAT_PARTICIPANT_META", "false")
        .create()
}

fn chat_error(error: &laravel::Error) -> Option<&ChatError> {
    error.downcast_ref::<ChatError>()
}

#[laravel::test(app = create)]
async fn each_kind_is_checked_by_its_resolver(_app: Application) -> laravel::Result<()> {
    let contact = ParticipantRef::new("contact", "c_81f2");
    let phone = ParticipantRef::new("phone", "+263771234567");
    let bot = ParticipantRef::new("bot", "helper");

    let conversation = NewConversation::group([user(1), contact.clone(), phone.clone(), bot])
        .start()
        .await?;
    assert_eq!(conversation.participants().await?.len(), 4);

    for stranger in [
        user(99),
        ParticipantRef::new("contact", "nobody"),
        ParticipantRef::new("phone", "not a number"),
        ParticipantRef::new("slack", "U024BE7LH"),
    ] {
        let error = conversation
            .add_participants(std::slice::from_ref(&stranger))
            .await
            .expect_err("unknown participant");
        assert!(
            matches!(chat_error(&error), Some(ChatError::UnknownParticipant(key)) if *key == stranger.key()),
            "{stranger}: {error}"
        );
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn malformed_participants_are_refused(_app: Application) -> laravel::Result<()> {
    for bad in [
        ParticipantRef::new("user", ""),
        ParticipantRef::new("user", "a\nb"),
        ParticipantRef::new("user", "9".repeat(musonza_chat::MAX_ID_CHARS + 1)),
    ] {
        let error = check(&[bad]).await.expect_err("malformed");
        assert!(matches!(
            chat_error(&error),
            Some(ChatError::InvalidParticipant(_))
        ));
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failing_resolver_refuses_or_lets_through(_app: Application) -> laravel::Result<()> {
    let error = NewConversation::group([user(1), ParticipantRef::new("ldap", "ada")])
        .start()
        .await
        .expect_err("ldap is down");
    assert!(matches!(
        chat_error(&error),
        Some(ChatError::ParticipantLookupFailed(kind)) if kind == "ldap"
    ));

    let conversation = NewConversation::group([user(1), ParticipantRef::new("sso", "ada")])
        .start()
        .await?;
    let members = conversation.participants().await?;
    assert_eq!(members.len(), 2);
    assert!(members[1].meta.is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn members_keep_a_snapshot_of_who_they_are(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(1), ParticipantRef::new("contact", "c_7")])
        .start()
        .await?;

    let members = conversation.participants().await?;
    assert_eq!(members[0].meta, Some(json!({ "name": "Alice" })));
    assert_eq!(members[1].meta, Some(json!({ "name": "Contact c_7" })));

    // A rename reaches every membership once the app asks.
    Participant::query()
        .filter(Participant::of(&user(1)))
        .update()
        .meta(Some(json!({ "name": "stale" })))
        .await?;
    refresh_meta(&[user(1)]).await?;
    let members = conversation.participants().await?;
    assert_eq!(members[0].meta, Some(json!({ "name": "Alice" })));

    Ok(())
}

#[laravel::test(app = without_meta)]
async fn snapshots_can_be_turned_off(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;

    assert!(
        conversation
            .participants()
            .await?
            .iter()
            .all(|member| member.meta.is_none())
    );
    // Details still come from the resolver.
    let details = participant_details([user(2)]).await?;
    assert_eq!(details[&user(2)], json!({ "name": "Bob" }));

    Ok(())
}

#[laravel::test(app = create)]
async fn string_ids_work_everywhere(_app: Application) -> laravel::Result<()> {
    let contact = ParticipantRef::new("contact", "c_0b5e:7|x");

    let direct = Conversation::find_or_start_direct(&user(1), &contact).await?;
    let again = Conversation::find_or_start_direct(&contact, &user(1)).await?;
    assert_eq!(direct.id, again.id);

    let mut direct = direct;
    direct.send(&contact, "Hi from the CRM").await?;
    assert_eq!(direct.unread_count(&user(1)).await?, 1);

    let rows = inbox(&contact, Default::default()).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].conversation.id, direct.id);

    Ok(())
}

#[laravel::test(app = create)]
async fn very_long_ids_still_get_one_direct_conversation(_app: Application) -> laravel::Result<()> {
    let a = ParticipantRef::new("contact", format!("c_{}", "a".repeat(180)));
    let b = ParticipantRef::new("contact", format!("c_{}", "b".repeat(180)));

    let first = Conversation::find_or_start_direct(&a, &b).await?;
    let second = Conversation::find_or_start_direct(&b, &a).await?;
    assert_eq!(first.id, second.id);
    assert!(first.direct_key.unwrap().starts_with("sha256:"));

    Ok(())
}

#[laravel::test(app = create)]
async fn the_routes_take_string_or_number_ids(app: Application) -> laravel::Result<()> {
    let response = app
        .post("/api/chat/conversations")
        .header("x-user", "1")
        .json(json!({ "participant_ids": ["2", 3] }))
        .await;
    response.assert_created();
    let body = response.json();
    assert_eq!(body["participants"][1]["messageable_id"], "2");
    assert_eq!(body["participants"][1]["details"], json!({ "name": "Bob" }));
    assert_eq!(
        body["participants"][2]["details"],
        json!({ "name": "Carol" })
    );

    app.post("/api/chat/conversations")
        .header("x-user", "1")
        .json(json!({ "participant_ids": ["99"] }))
        .await
        .assert_unprocessable();

    app.post("/api/chat/conversations")
        .header("x-user", "1")
        .json(json!({ "participant_ids": [{ "id": 2 }] }))
        .await
        .assert_unprocessable();

    Ok(())
}

#[laravel::test(app = create)]
async fn cached_resolvers_ask_once_per_id(_app: Application) -> laravel::Result<()> {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = {
        let calls = calls.clone();
        move |ids: Vec<ParticipantId>| {
            calls.fetch_add(ids.len(), Ordering::SeqCst);
            known_users(ids)
        }
    };
    let resolver = cached(Duration::from_secs(60), counted);
    let ids: Vec<ParticipantId> = vec![1.into(), 2.into(), 99.into()];

    let first = resolver.resolve("user", &ids).await?;
    assert_eq!(first.len(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    // 1 and 2 come from the cache; 99 wasn't found, so it is asked again.
    let second = resolver.resolve("user", &ids).await?;
    assert_eq!(second, first);
    assert_eq!(calls.load(Ordering::SeqCst), 4);

    Ok(())
}

async fn set_meta(who: &ParticipantRef, meta: serde_json::Value) -> laravel::Result<()> {
    Participant::query()
        .filter(Participant::of(who))
        .update()
        .meta(Some(meta))
        .await?;
    Ok(())
}

#[laravel::test(app = create)]
async fn stale_snapshots_are_refreshed_in_pages(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2), ParticipantRef::new("sso", "ada")])
        .start()
        .await?;
    NewConversation::group([user(1), user(3)]).start().await?;
    set_meta(&user(1), json!({ "name": "stale" })).await?;
    set_meta(&user(2), json!({ "name": "stale" })).await?;

    // Nothing is a day old yet.
    assert_eq!(refresh_stale_meta(Duration::from_secs(86_400), 1).await?, 0);

    app.travel(2.days());
    // Bob was refreshed just now, so only he keeps his (wrong) name.
    refresh_meta(&[user(2)]).await?;
    set_meta(&user(2), json!({ "name": "Bobby" })).await?;

    // A page of one at a time still reaches everyone; Alice's two
    // memberships are updated together.
    let changed = refresh_stale_meta(Duration::from_secs(86_400), 1).await?;
    assert_eq!(changed, 3);

    let members = group.participants().await?;
    assert_eq!(members[0].meta, Some(json!({ "name": "Alice" })));
    assert_eq!(members[1].meta, Some(json!({ "name": "Bobby" })));
    // The fail-open kind has no resolver answer, so it is left alone.
    assert!(members[2].meta.is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn the_job_runs_the_refresh(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    set_meta(&user(1), json!({ "name": "stale" })).await?;
    app.travel(2.days());

    laravel::queue::dispatch(RefreshParticipantMeta::older_than(Duration::from_secs(
        3_600,
    )))
    .await?;

    let members = group.participants().await?;
    assert_eq!(members[0].meta, Some(json!({ "name": "Alice" })));

    Ok(())
}

#[laravel::test(app = without_meta)]
async fn no_refresh_without_snapshots(app: Application) -> laravel::Result<()> {
    NewConversation::group([user(1), user(2)]).start().await?;
    app.travel(2.days());

    assert_eq!(refresh_stale_meta(Duration::from_secs(60), 100).await?, 0);

    Ok(())
}

static ASKED: AtomicUsize = AtomicUsize::new(0);

fn counting() -> Application {
    common::configure()
        .with_services(|app| {
            app.chat_participants()
                .kind("user", known_users)
                .kind("phone", |ids: Vec<ParticipantId>| async move {
                    ASKED.fetch_add(ids.len(), Ordering::SeqCst);
                    Ok(ids
                        .into_iter()
                        .map(|id| (id, serde_json::Value::Null))
                        .collect::<Resolved>())
                })
                .kind("sso", fail_open(down));
        })
        .create()
}

#[laravel::test(app = counting)]
async fn people_without_details_wait_until_they_are_due(app: Application) -> laravel::Result<()> {
    let day = Duration::from_secs(86_400);
    let group = NewConversation::group([
        user(1),
        ParticipantRef::new("phone", "+15550100"),
        ParticipantRef::new("sso", "ada"),
    ])
    .start()
    .await?;
    set_meta(&user(1), json!({ "name": "stale" })).await?;
    app.travel(2.days());
    ASKED.store(0, Ordering::SeqCst);

    assert_eq!(refresh_stale_meta(day, 10).await?, 1);
    assert_eq!(ASKED.load(Ordering::SeqCst), 1);

    // Answered without details, so there is no need to ask again yet. The
    // kind whose resolver is down stays due.
    assert_eq!(refresh_stale_meta(day, 10).await?, 0);
    assert_eq!(ASKED.load(Ordering::SeqCst), 1);
    let members = group.participants().await?;
    assert_eq!(members[0].meta, Some(json!({ "name": "Alice" })));
    assert!(members[1].meta.is_none());
    assert!(members[1].meta_refreshed_at.is_some());
    assert!(members[2].meta_refreshed_at.is_none());

    app.travel(4.days());
    refresh_stale_meta(day, 10).await?;
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_job_can_go_on_from_a_membership(app: Application) -> laravel::Result<()> {
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    set_meta(&user(1), json!({ "name": "stale" })).await?;
    set_meta(&user(2), json!({ "name": "stale" })).await?;
    app.travel(2.days());

    laravel::queue::dispatch(RefreshParticipantMeta {
        after_id: group.participants().await?[0].id,
        ..Default::default()
    })
    .await?;

    let members = group.participants().await?;
    assert_eq!(members[0].meta, Some(json!({ "name": "stale" })));
    assert_eq!(members[1].meta, Some(json!({ "name": "Bob" })));

    Ok(())
}

/// MySQL and MariaDB compare text without regard to case or accents, unless
/// the column says otherwise.
#[laravel::test(app = common::create)]
async fn ids_that_differ_in_case_or_accents_are_different_people(
    _app: Application,
) -> laravel::Result<()> {
    let ann = ParticipantRef::new("contact", "c_81f2");
    let ben = ParticipantRef::new("contact", "c_81F2");
    let zoe = ParticipantRef::new("contact", "zoe");
    let accented = ParticipantRef::new("contact", "zoé");

    let mut direct = NewConversation::direct(&ann, &zoe).start().await?;
    let message = direct.send(&ann, "Just for Zoe").await?;

    for other in [&ben, &accented] {
        assert!(!direct.has_participant(other).await?, "{other:?}");
        assert!(
            inbox(other, Default::default()).await?.is_empty(),
            "{other:?}"
        );
        let error = message.react(other, "like").await.expect_err("outsider");
        assert!(matches!(
            error.downcast_ref::<ChatError>(),
            Some(ChatError::NotAParticipant(_))
        ));
    }

    let another = Conversation::find_or_start_direct(&ben, &zoe).await?;
    assert_ne!(another.id, direct.id);

    let group = NewConversation::group([ann, ben, zoe, accented])
        .start()
        .await?;
    assert_eq!(group.participants().await?.len(), 4);

    assert!(
        message
            .react(&ParticipantRef::new("contact", "zoe"), "like")
            .await?
    );
    assert!(
        message
            .react(&ParticipantRef::new("contact", "zoe"), "Like")
            .await?
    );
    assert_eq!(message.reactions().await?.len(), 2);

    Ok(())
}
