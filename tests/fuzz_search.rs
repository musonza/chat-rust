//! Fuzzing search: generated terms and message bodies, through the library
//! and the JSON route, on whichever database `TEST_DATABASE_URL` picks.
//! See `tests/common/fuzz.rs` for `FUZZ_SEED` and `FUZZ_CASES`.

mod common;

use common::fuzz::{cases, encode, nasty_text, samples, seed};
use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::db::Driver;
use laravel::testing::prelude::*;
use musonza_chat::{ChatError, MessageSearch, NewConversation, search_messages};
use proptest::prelude::*;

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

#[laravel::test(app = create)]
async fn any_terms_search_without_failing(app: Application) -> laravel::Result<()> {
    let mut mine = NewConversation::group([user(1), user(2)]).start().await?;
    for body in [
        "Dinner on Friday?",
        "100% sure_thing",
        "naïve café",
        "a \"quoted\" word",
    ] {
        mine.send(&user(2), body).await?;
    }
    let mut theirs = NewConversation::direct(&user(2), &user(3)).start().await?;
    let secret = theirs.send(&user(2), "Dinner secret").await?;

    for (index, terms) in samples(nasty_text(12), cases(256)).into_iter().enumerate() {
        let case = format!("seed {} case {index}: {terms:?}", seed());

        match search_messages(&user(1), MessageSearch::new(terms.clone())).await {
            Ok(hits) => {
                assert!(
                    hits.iter().all(|hit| hit.conversation_id == mine.id),
                    "{case}: found a message from someone else's conversation"
                );
                assert!(hits.iter().all(|hit| hit.id != secret.id), "{case}");
            }
            Err(error) => match error.downcast_ref::<ChatError>() {
                Some(ChatError::EmptySearch) => {}
                _ => panic!("{case}: {error:#}"),
            },
        }

        let response = app
            .get(format!("/api/chat/messages/search?q={}", encode(&terms)))
            .acting_as(&ALICE)
            .await;
        let status = response.status().as_u16();
        assert!(
            matches!(status, 200 | 400 | 422),
            "{case}: the route answered {status}: {}",
            response.text()
        );
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn any_body_is_stored_and_found_by_its_words(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    // While MySQL writes its full-text index from memory to disk, a search
    // can miss a row for a moment, about once in 2,000 rows.
    let attempts = match common::chat_connection()?.driver() {
        Driver::MySql | Driver::MariaDb => 20,
        _ => 1,
    };

    for (index, (noise, before)) in samples((nasty_text(10), any::<bool>()), cases(128))
        .into_iter()
        .enumerate()
    {
        // A made-up word no stemmer or stop list touches, so every database
        // must find it.
        let marker = format!("zqx{index}vk");
        let body = if before {
            format!("{marker} {noise}")
        } else {
            format!("{noise} {marker}")
        };
        let case = format!("seed {} case {index}: {body:?}", seed());

        let sent = conversation
            .send(&user(2), body.as_str())
            .await
            .unwrap_or_else(|error| panic!("{case}: {error:#}"));

        let mut hits = Vec::new();
        for _ in 0..attempts {
            hits = search_messages(&user(1), MessageSearch::new(marker.clone()))
                .await
                .unwrap_or_else(|error| panic!("{case}: {error:#}"));
            if !hits.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(
            hits.iter().map(|hit| hit.id).collect::<Vec<_>>(),
            [sent.id],
            "{case}"
        );
        assert_eq!(hits[0].body, sent.body, "{case}");
    }

    Ok(())
}
