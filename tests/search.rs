mod common;

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::db::{AssertSqlSafe, Driver};
use laravel::model::row;
use laravel::testing::prelude::*;
use musonza_chat::{
    ChatError, Message, MessagePage, MessageSearch, NewConversation, OutgoingMessage, TABLE_PREFIX,
    search_messages,
};

fn with_routes() -> laravel::foundation::ApplicationBuilder {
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
}

fn create() -> Application {
    with_routes().create()
}

fn encrypting() -> Application {
    with_routes()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

macro_rules! fails_with {
    ($result:expr, $pattern:pat) => {
        matches!(
            $result
                .expect_err("should fail")
                .downcast_ref::<ChatError>(),
            Some($pattern)
        )
    };
}

/// MySQL keeps new rows' words in memory and writes them to the full-text
/// index every few thousand rows. A search at that moment finds nothing. This
/// writes them now, so that it doesn't happen in the middle of a test.
async fn write_search_index() -> laravel::Result<()> {
    let connection = common::chat_connection()?;
    if matches!(connection.driver(), Driver::MySql | Driver::MariaDb) {
        let sql = format!("optimize table {TABLE_PREFIX}messages");
        connection.query(AssertSqlSafe(sql)).statement().await?;
    }

    Ok(())
}

const ALICE: User = User { id: 1 };
const MALLORY: User = User { id: 66 };

fn bodies(messages: &[musonza_chat::Message]) -> Vec<&str> {
    messages.iter().map(|m| m.body.as_str()).collect()
}

#[laravel::test(app = create)]
async fn finds_matching_messages_newest_first(_app: Application) -> laravel::Result<()> {
    let mut trip = NewConversation::group([user(1), user(2)]).start().await?;
    trip.send(&user(1), "Dinner on Friday?").await?;
    trip.send(&user(2), "Lunch works better").await?;
    trip.send(&user(2), "Friday dinner it is").await?;

    let mut work = NewConversation::direct(&user(1), &user(3)).start().await?;
    work.send(&user(3), "Team dinner next week").await?;

    // Someone else's conversation never shows up.
    let mut other = NewConversation::direct(&user(2), &user(3)).start().await?;
    other.send(&user(2), "Secret dinner plans").await?;

    let hits = search_messages(&user(1), MessageSearch::new("dinner")).await?;
    assert_eq!(
        bodies(&hits),
        [
            "Team dinner next week",
            "Friday dinner it is",
            "Dinner on Friday?"
        ]
    );

    // Every word must match, in any order and case.
    let hits = search_messages(&user(1), MessageSearch::new("FRIDAY dinner")).await?;
    assert_eq!(bodies(&hits), ["Friday dinner it is", "Dinner on Friday?"]);

    // One conversation, paged.
    let page = trip
        .search_messages(&user(1), "dinner", MessagePage::latest(1))
        .await?;
    assert_eq!(bodies(&page), ["Friday dinner it is"]);
    let next = trip
        .search_messages(&user(1), "dinner", MessagePage::before(page[0].id, 1))
        .await?;
    assert_eq!(bodies(&next), ["Dinner on Friday?"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn leaves_out_what_the_searcher_cannot_see(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(2), "old pizza").await?;
    conversation.clear(&user(1)).await?;

    let deleted = conversation.send(&user(2), "deleted pizza").await?;
    deleted.delete_for(&user(1)).await?;

    let mut unsent = conversation.send(&user(2), "unsent pizza").await?;
    unsent.unsend(&user(2)).await?;

    conversation
        .send(&user(2), OutgoingMessage::text("new pizza"))
        .await?;

    let hits = search_messages(&user(1), MessageSearch::new("pizza")).await?;
    assert_eq!(bodies(&hits), ["new pizza"]);

    let hits = search_messages(
        &user(1),
        MessageSearch::new("pizza").in_conversation(conversation.id),
    )
    .await?;
    assert_eq!(bodies(&hits), ["new pizza"]);

    // Bob still finds everything but the unsent message.
    let hits = search_messages(&user(2), MessageSearch::new("pizza")).await?;
    assert_eq!(bodies(&hits), ["new pizza", "deleted pizza", "old pizza"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn refuses_blank_terms_and_strangers(_app: Application) -> laravel::Result<()> {
    let conversation = NewConversation::group([user(1), user(2)]).start().await?;

    assert!(fails_with!(
        search_messages(&user(1), MessageSearch::new("   ")).await,
        ChatError::EmptySearch
    ));
    assert!(fails_with!(
        search_messages(
            &user(66),
            MessageSearch::new("hi").in_conversation(conversation.id)
        )
        .await,
        ChatError::NotAParticipant(_)
    ));

    Ok(())
}

#[laravel::test(app = create)]
async fn like_wildcards_are_plain_text(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(2), "50% off today").await?;
    conversation.send(&user(2), "nothing to see").await?;

    let hits = search_messages(&user(1), MessageSearch::new("%")).await?;
    let driver = common::chat_connection()?.driver();
    if driver != Driver::Postgres {
        assert_eq!(bodies(&hits), ["50% off today"]);
    }

    Ok(())
}

/// MySQL's full-text index has no words of one or two letters, and none of
/// the most common English ones.
#[laravel::test(app = create)]
async fn short_and_common_words_do_not_hide_matches(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(2), "Is the js bundle ok?").await?;
    conversation
        .send(&user(2), "The css bundle is fine")
        .await?;

    let hits = search_messages(&user(1), MessageSearch::new("the bundle is")).await?;
    assert_eq!(
        bodies(&hits),
        ["The css bundle is fine", "Is the js bundle ok?"]
    );
    let hits = search_messages(&user(1), MessageSearch::new("bundle js")).await?;
    assert_eq!(bodies(&hits), ["Is the js bundle ok?"]);
    let hits = search_messages(&user(1), MessageSearch::new("ok")).await?;
    assert_eq!(bodies(&hits), ["Is the js bundle ok?"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn words_after_html_like_tags_are_found(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation
        .send(&user(2), "use the <script> tag to load bundle.js")
        .await?;
    conversation
        .send(&user(2), "wrap it in<style>margins then")
        .await?;

    let hits = search_messages(&user(1), MessageSearch::new("bundle.js")).await?;
    assert_eq!(bodies(&hits), ["use the <script> tag to load bundle.js"]);
    let hits = search_messages(&user(1), MessageSearch::new("margins")).await?;
    assert_eq!(bodies(&hits), ["wrap it in<style>margins then"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn nul_characters_are_dropped_from_bodies_and_terms(
    _app: Application,
) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    let mut sent = conversation.send(&user(2), "nul\0 byte here").await?;
    assert_eq!(sent.body, "nul byte here");

    sent.edit(&user(2), "edited\0 nul").await?;
    assert_eq!(sent.body, "edited nul");

    let hits = search_messages(&user(1), MessageSearch::new("edi\0ted")).await?;
    assert_eq!(bodies(&hits), ["edited nul"]);
    assert!(fails_with!(
        search_messages(&user(1), MessageSearch::new("\0 \0")).await,
        ChatError::EmptySearch
    ));

    Ok(())
}

#[laravel::test(app = encrypting)]
async fn encrypted_messages_are_not_searchable(_app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(2), "hidden treasure").await?;

    let hits = search_messages(&user(1), MessageSearch::new("treasure")).await?;
    assert!(hits.is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn searches_through_the_api(app: Application) -> laravel::Result<()> {
    let mut conversation = NewConversation::group([user(1), user(2)]).start().await?;
    conversation.send(&user(2), "Meet at the station").await?;
    conversation.send(&user(2), "Running late").await?;

    app.get("/api/chat/messages/search?q=station")
        .acting_as(&ALICE)
        .await
        .assert_ok()
        .assert_json_count(1)
        .assert_json_path("0.body", "Meet at the station")
        .assert_json_path("0.conversation_id", conversation.id);

    app.get(format!(
        "/api/chat/messages/search?q=late&conversation_id={}",
        conversation.id
    ))
    .acting_as(&ALICE)
    .await
    .assert_ok()
    .assert_json_count(1);

    app.get(format!(
        "/api/chat/messages/search?q=late&conversation_id={}",
        conversation.id
    ))
    .acting_as(&MALLORY)
    .await
    .assert_not_found();

    // Blank terms fail validation.
    app.get("/api/chat/messages/search?q=%20%20")
        .acting_as(&ALICE)
        .await
        .assert_client_error();

    Ok(())
}

#[laravel::test(app = create)]
async fn rare_words_are_found_behind_many_newer_messages(_app: Application) -> laravel::Result<()> {
    let mut group = NewConversation::group([user(1), user(2)]).start().await?;
    let first = group.send(&user(1), "zebra one").await?;
    group.send(&user(1), "zebra two").await?;
    // More messages than the search on PostgreSQL checks one by one before
    // it turns to the index.
    Message::insert((0..2_100).map(|n| {
        row!(Message {
            conversation_id: group.id,
            sender_type: "user",
            sender_id: "2",
            body: format!("filler {n}"),
        })
    }))
    .await?;
    group.send(&user(2), "zebra three").await?;
    write_search_index().await?;

    // Newest first, whether the matches are recent, old, or both.
    let hits = search_messages(&user(1), MessageSearch::new("zebra")).await?;
    assert_eq!(bodies(&hits), ["zebra three", "zebra two", "zebra one"]);

    let page = search_messages(&user(1), MessageSearch::new("zebra").limit(1)).await?;
    assert_eq!(bodies(&page), ["zebra three"]);
    let next = group
        .search_messages(&user(1), "zebra", MessagePage::before(page[0].id, 1))
        .await?;
    assert_eq!(bodies(&next), ["zebra two"]);
    let last = search_messages(
        &user(1),
        MessageSearch::new("zebra").before(next[0].id).limit(5),
    )
    .await?;
    assert_eq!(last[0].id, first.id);
    assert_eq!(last.len(), 1);

    let common = search_messages(&user(1), MessageSearch::new("filler").limit(2)).await?;
    assert_eq!(bodies(&common), ["filler 2099", "filler 2098"]);

    Ok(())
}

#[laravel::test(app = create)]
async fn common_words_are_found_behind_many_newer_messages(
    _app: Application,
) -> laravel::Result<()> {
    let mut other = NewConversation::group([user(4), user(5)]).start().await?;
    other.send(&user(4), "harbour lights").await?;
    other.send(&user(4), "harbour zebra").await?;
    let group = NewConversation::group([user(1), user(2)]).start().await?;
    // Enough matches for the search on PostgreSQL to take the word as
    // common, then more messages without it than its first two steps cover.
    for (word, count) in [("harbour", 10_100), ("filler", 20_100)] {
        for start in (0..count).step_by(1_000) {
            Message::insert((start..count.min(start + 1_000)).map(|n| {
                row!(Message {
                    conversation_id: group.id,
                    sender_type: "user",
                    sender_id: "2",
                    body: format!("{word} {n}"),
                })
            }))
            .await?;
        }
    }

    write_search_index().await?;

    let hits = search_messages(&user(1), MessageSearch::new("harbour").limit(2)).await?;
    assert_eq!(bodies(&hits), ["harbour 10099", "harbour 10098"]);

    let next = search_messages(
        &user(1),
        MessageSearch::new("harbour").before(hits[1].id).limit(1),
    )
    .await?;
    assert_eq!(bodies(&next), ["harbour 10097"]);

    // Someone outside the group finds nothing in it.
    let hits = search_messages(&user(3), MessageSearch::new("harbour")).await?;
    assert!(hits.is_empty());
    let hits = search_messages(&user(4), MessageSearch::new("harbour")).await?;
    assert_eq!(bodies(&hits), ["harbour zebra", "harbour lights"]);
    // A rare word next to a common one, in either order.
    for terms in ["harbour zebra", "zebra harbour"] {
        let hits = search_messages(&user(4), MessageSearch::new(terms)).await?;
        assert_eq!(bodies(&hits), ["harbour zebra"]);
        let hits = search_messages(&user(1), MessageSearch::new(terms)).await?;
        assert!(hits.is_empty());
    }

    Ok(())
}

/// On MySQL and MariaDB, a word that is common on the site but rare in a long
/// history is found by reading that history back step by step.
#[laravel::test(app = create)]
async fn words_common_elsewhere_are_found_in_a_long_history(
    _app: Application,
) -> laravel::Result<()> {
    let mut mine = NewConversation::group([user(1), user(2)]).start().await?;
    let others = NewConversation::group([user(3), user(4)]).start().await?;
    mine.send(&user(1), "lantern one").await?;
    mine.send(&user(1), "lantern two").await?;
    for (conversation_id, word, count) in [
        (others.id, "lantern", 22_000),
        (mine.id, "filler", 10_000),
        (mine.id, "lantern", 1),
        (mine.id, "filler", 10_100),
    ] {
        for start in (0..count).step_by(1_000) {
            Message::insert((start..count.min(start + 1_000)).map(|n| {
                row!(Message {
                    conversation_id: conversation_id,
                    sender_type: "user",
                    sender_id: "2",
                    body: format!("{word} {n}"),
                })
            }))
            .await?;
        }
    }
    write_search_index().await?;

    let hits = search_messages(&user(1), MessageSearch::new("lantern")).await?;
    assert_eq!(bodies(&hits), ["lantern 0", "lantern two", "lantern one"]);
    let page = search_messages(&user(1), MessageSearch::new("lantern").limit(2)).await?;
    assert_eq!(bodies(&page), ["lantern 0", "lantern two"]);
    let next = mine
        .search_messages(&user(1), "lantern", MessagePage::before(page[1].id, 2))
        .await?;
    assert_eq!(bodies(&next), ["lantern one"]);

    Ok(())
}

/// Searches read the newest messages one by one, and find older ones with the
/// database's full-text index. Both must find the same messages.
#[laravel::test(app = create)]
async fn words_match_the_same_in_new_and_old_messages(_app: Application) -> laravel::Result<()> {
    let long = "A long answer. ".repeat(300);
    let texts = [
        "Hello!",
        "say \"hello\", world",
        "othello",
        "hello_there",
        "Meet at the café",
        "meet at the CAFE",
        "die Straße",
        "die Strasse",
        "a message",
        "ancient æther and aether",
        "I don't know",
        "don t panic",
        "open app.js now",
        "state-of-the-art",
        "state of the union",
        "привет, мир",
        "नमस्ते हिन्दी",
        "100% sure",
        "foo_bar",
        "fooxbar",
        "re: numbers",
        &format!("{long} the ending"),
    ];
    let searches = [
        "hello",
        "HELLO world",
        "\"hello\"",
        "hello_there",
        "café",
        "cafe",
        "strasse",
        "Straße",
        "message",
        "aether",
        "æther",
        "don't",
        "don't know",
        "app.js",
        "state-of-the-art",
        "state of",
        "привет",
        "हिन्दी",
        "100%",
        "foo_bar",
        "re:numbers",
        "the ending",
        "answer",
        "missing",
        "hello missing",
    ];

    let mut group = NewConversation::group([user(1), user(2)]).start().await?;
    for text in texts {
        group.send(&user(1), text).await?;
    }
    let mut new = Vec::new();
    for terms in searches {
        let hits = search_messages(&user(1), MessageSearch::new(terms)).await?;
        new.push((terms, bodies(&hits).join(" | ")));
    }
    if matches!(
        common::chat_connection()?.driver(),
        Driver::MySql | Driver::MariaDb
    ) {
        assert_eq!(new[0].1, "say \"hello\", world | Hello!");
    }

    Message::insert((0..2_100).map(|n| {
        row!(Message {
            conversation_id: group.id,
            sender_type: "user",
            sender_id: "2",
            body: format!("filler n{n}"),
        })
    }))
    .await?;
    write_search_index().await?;

    for (terms, found) in new {
        let hits = search_messages(&user(1), MessageSearch::new(terms)).await?;
        assert_eq!(bodies(&hits).join(" | "), found, "{terms}");
    }

    Ok(())
}
