//! Searching with an engine the application plugs in.

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::{HeaderGuard, User, user};
use laravel::auth::Authenticate;
use laravel::container::Inject;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use musonza_chat::{
    ChatError, Conversation, EngineQuery, IndexAllMessages, IndexMessages, Message,
    MessageDocument, MessagePage, MessageSearch, MessageSearchEngine, NewConversation,
    OnSearchError, RegistersMessageSearchEngine, search_messages,
};
use tokio::sync::Notify;

/// An engine in memory. It matches anywhere in a word, unlike the database
/// on PostgreSQL, and its switches make it misbehave.
#[derive(Clone, Default)]
struct Memory(Arc<Inner>);

#[derive(Default)]
struct Inner {
    documents: Mutex<BTreeMap<i64, MessageDocument>>,
    queries: Mutex<Vec<EngineQuery>>,
    /// Every call fails.
    down: AtomicBool,
    /// Searches fail instead of going to the database.
    refuses: AtomicBool,
    /// It ignores who may see what.
    careless: AtomicBool,
    /// It answers oldest first, twice, and ignores `before`.
    muddled: AtomicBool,
    /// It says on `asked` that a search came in, and answers after `go_on`.
    slow: AtomicBool,
    asked: Notify,
    go_on: Notify,
    /// Text to set on a message while the engine is writing it.
    edit_while_indexing: Mutex<Option<(i64, String)>>,
}

impl Memory {
    fn set(&self, switch: impl Fn(&Inner) -> &AtomicBool, on: bool) {
        switch(&self.0).store(on, Ordering::SeqCst);
    }

    fn check_up(&self) -> laravel::Result<()> {
        if self.0.down.load(Ordering::SeqCst) {
            return Err(laravel::abort_with(500, "the engine is down"));
        }
        Ok(())
    }

    fn body(&self, id: i64) -> Option<String> {
        let documents = self.0.documents.lock().unwrap();
        documents.get(&id).map(|document| document.body.clone())
    }

    fn ids(&self) -> Vec<i64> {
        self.0.documents.lock().unwrap().keys().copied().collect()
    }

    fn forget_everything(&self) {
        self.0.documents.lock().unwrap().clear();
    }

    /// The queries since the last call.
    fn queries(&self) -> Vec<EngineQuery> {
        std::mem::take(&mut self.0.queries.lock().unwrap())
    }
}

impl MessageSearchEngine for Memory {
    async fn search(&self, query: &EngineQuery) -> laravel::Result<Vec<i64>> {
        self.0.queries.lock().unwrap().push(query.clone());
        if self.0.slow.load(Ordering::SeqCst) {
            self.0.asked.notify_one();
            self.0.go_on.notified().await;
        }
        self.check_up()?;

        let careless = self.0.careless.load(Ordering::SeqCst);
        let muddled = self.0.muddled.load(Ordering::SeqCst);
        let documents = self.0.documents.lock().unwrap();
        let mut ids: Vec<i64> = documents
            .values()
            .rev()
            .filter(|document| document.body.contains(&query.terms))
            .filter(|document| {
                careless
                    || query.conversations.iter().any(|scope| {
                        scope.conversation_id == document.conversation_id
                            && document.id > scope.after
                    })
            })
            .filter(|document| muddled || query.before.is_none_or(|before| document.id < before))
            .map(|document| document.id)
            .take(query.limit as usize)
            .collect();
        if muddled {
            ids.reverse();
            ids.extend(ids.clone());
        }

        Ok(ids)
    }

    async fn index(&self, messages: &[MessageDocument]) -> laravel::Result<()> {
        self.check_up()?;

        // Someone edits the message, and that edit is indexed, before this
        // slower write of the old text lands.
        let edit = self.0.edit_while_indexing.lock().unwrap().take();
        if let Some((id, body)) = edit {
            let mut message = Message::find(id).await?.unwrap();
            let sender = message.sender();
            message.edit(&sender, body).await?;
        }

        let mut documents = self.0.documents.lock().unwrap();
        for message in messages {
            documents.insert(message.id, message.clone());
        }

        Ok(())
    }

    async fn remove(&self, ids: &[i64]) -> laravel::Result<()> {
        self.check_up()?;

        let mut documents = self.0.documents.lock().unwrap();
        for id in ids {
            documents.remove(id);
        }

        Ok(())
    }

    fn on_error(&self) -> OnSearchError {
        if self.0.refuses.load(Ordering::SeqCst) {
            OnSearchError::Refuse
        } else {
            OnSearchError::UseDatabase
        }
    }
}

fn configure() -> ApplicationBuilder {
    common::configure()
        .with_services(|app| {
            let memory = Memory::default();
            app.instance(HeaderGuard);
            app.instance(memory.clone());
            app.chat_search_engine(memory);
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route
                    .prefix("/chat")
                    .middleware(Authenticate::via::<HeaderGuard>())
                    .group(musonza_chat::http::routes::<User>);
            });
        })
}

fn create() -> Application {
    configure().create()
}

fn switched_off() -> Application {
    configure()
        .with_env("CHAT_SEARCH_WITH_ENGINE", "false")
        .create()
}

fn encrypted() -> Application {
    configure()
        .with_env("CHAT_ENCRYPT_MESSAGES", "true")
        .create()
}

async fn memory() -> laravel::Result<Inject<Memory>> {
    laravel::resolve::<Memory>().await
}

async fn group(members: &[i64]) -> laravel::Result<Conversation> {
    let members: Vec<_> = members.iter().map(|id| user(*id)).collect();
    NewConversation::group(members).start().await
}

fn ids(messages: &[Message]) -> Vec<i64> {
    messages.iter().map(|message| message.id).collect()
}

#[laravel::test(app = create)]
async fn the_engine_finds_messages() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let mut others = group(&[1, 3]).await?;
    let first = friends.send(&user(1), "dinnertime").await?;
    let second = others.send(&user(3), "late dinnertime").await?;
    friends.send(&user(2), "lunch").await?;

    // Only the engine matches inside a word.
    let found = search_messages(&user(1), MessageSearch::new(" nnerti ")).await?;
    assert_eq!(ids(&found), [second.id, first.id]);
    assert_eq!(found[1].body, "dinnertime");

    let queries = memory.queries();
    assert_eq!(queries.len(), 1);
    assert_eq!(queries[0].terms, "nnerti");
    assert_eq!(queries[0].who, user(1));
    assert_eq!(queries[0].conversations.len(), 2);

    let found = friends
        .search_messages(&user(1), "nnerti", MessagePage::latest(10))
        .await?;
    assert_eq!(ids(&found), [first.id]);
    let queries = memory.queries();
    assert_eq!(queries[0].conversations.len(), 1);
    assert_eq!(queries[0].conversations[0].conversation_id, friends.id);
    assert_eq!(queries[0].conversations[0].after, 0);

    // Someone in no conversation, and someone in another one.
    assert!(
        search_messages(&user(9), MessageSearch::new("nnerti"))
            .await?
            .is_empty()
    );
    let error = search_messages(
        &user(3),
        MessageSearch::new("nnerti").in_conversation(friends.id),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::NotAParticipant(_))
    ));
    assert!(memory.queries().is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn a_careless_engine_shows_nobody_what_they_may_not_see() -> laravel::Result<()> {
    let memory = memory().await?;
    memory.set(|inner| &inner.careless, true);
    let mut friends = group(&[1, 2]).await?;
    let mut others = group(&[2, 3]).await?;

    let before_clearing = friends.send(&user(2), "dinner one").await?;
    friends.clear(&user(1)).await?;
    let deleted = friends.send(&user(2), "dinner two").await?;
    deleted.delete_for(&user(1)).await?;
    let mut unsent = friends.send(&user(2), "dinner three").await?;
    let seen = friends.send(&user(2), "dinner four").await?;
    let elsewhere = others.send(&user(2), "dinner five").await?;
    friends.add_participants(&[user(4)]).await?;
    let after_joining = friends.send(&user(1), "dinner six").await?;

    // The engine missed that this one was unsent.
    unsent.unsend(&user(2)).await?;
    let mut stale = memory.0.documents.lock().unwrap()[&seen.id].clone();
    stale.id = unsent.id;
    memory.index(&[stale]).await?;
    assert_eq!(memory.ids().len(), 6);

    let search = |who| search_messages(who, MessageSearch::new("dinner"));
    let (alice, bob, carol, dan) = (user(1), user(2), user(3), user(4));
    assert_eq!(ids(&search(&alice).await?), [after_joining.id, seen.id]);
    assert_eq!(
        ids(&search(&bob).await?),
        [
            after_joining.id,
            elsewhere.id,
            seen.id,
            deleted.id,
            before_clearing.id
        ]
    );
    assert_eq!(ids(&search(&carol).await?), [elsewhere.id]);
    assert_eq!(ids(&search(&dan).await?), [after_joining.id]);

    friends.remove_participants(&[user(4)]).await?;
    assert!(search(&dan).await?.is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn pages_fill_up_when_results_are_dropped() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let mut sent = Vec::new();
    for number in 0..40 {
        sent.push(friends.send(&user(2), format!("dinner {number}")).await?);
    }
    // Leaves every fourth one, and none of the newest twelve.
    let mut kept = Vec::new();
    for (index, message) in sent.iter().enumerate() {
        if index % 4 == 0 && index < 28 {
            kept.insert(0, message.id);
        } else {
            message.delete_for(&user(1)).await?;
        }
    }

    let mut paged = Vec::new();
    let mut search = MessageSearch::new("dinner").limit(3);
    loop {
        let page = search_messages(&user(1), search.clone()).await?;
        paged.extend(ids(&page));
        // As clients do: a short page is the last one.
        if page.len() < 3 {
            break;
        }
        search = search.before(page[2].id);
    }
    assert_eq!(paged, kept);

    // Each round asks for twice as many, from where the last one ended.
    memory.queries();
    search_messages(&user(1), MessageSearch::new("dinner").limit(3)).await?;
    let queries = memory.queries();
    assert_eq!(queries[0].limit, 3);
    assert_eq!(queries[1].limit, 6);
    assert_eq!(queries[1].before, Some(sent[37].id));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_search_stops_asking_after_eight_rounds() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    for _ in 0..300 {
        friends.send(&user(2), "dinner").await?;
    }
    friends.clear(&user(1)).await?;
    memory.set(|inner| &inner.careless, true);

    let found = search_messages(&user(1), MessageSearch::new("dinner").limit(1)).await?;
    assert!(found.is_empty());
    let asked: Vec<u64> = memory.queries().iter().map(|query| query.limit).collect();
    assert_eq!(asked, [1, 2, 4, 8, 16, 32, 64, 128]);

    Ok(())
}

#[laravel::test(app = create)]
async fn muddled_answers_come_back_in_order_and_once() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let mut sent = Vec::new();
    for number in 0..6 {
        sent.push(friends.send(&user(2), format!("dinner {number}")).await?.id);
    }
    sent.reverse();
    memory.set(|inner| &inner.muddled, true);

    let found = search_messages(&user(1), MessageSearch::new("dinner").limit(4)).await?;
    assert_eq!(ids(&found), sent[..4]);
    let found = search_messages(
        &user(1),
        MessageSearch::new("dinner").limit(10).before(sent[1]),
    )
    .await?;
    assert_eq!(ids(&found), sent[2..]);

    Ok(())
}

#[laravel::test(app = create)]
async fn changes_reach_the_engine() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let mut edited = friends.send(&user(1), "dinner").await?;
    let mut unsent = friends.send(&user(1), "dinner").await?;
    let mut removed = friends.send(&user(1), "dinner").await?;

    let document = memory.0.documents.lock().unwrap()[&edited.id].clone();
    assert_eq!(document.conversation_id, friends.id);
    assert_eq!(document.sender, user(1));
    assert_eq!(document.kind, "text");
    assert_eq!(document.created_at, edited.created_at);

    edited.edit(&user(1), "lunch").await?;
    unsent.unsend(&user(1)).await?;
    removed.remove().await?;

    assert_eq!(memory.ids(), [edited.id]);
    assert_eq!(memory.body(edited.id).as_deref(), Some("lunch"));

    // A change made with the app's own query.
    Message::query()
        .filter(Message::id.eq(edited.id))
        .update()
        .body("supper")
        .await?;
    laravel::queue::dispatch(IndexMessages {
        message_ids: vec![edited.id],
    })
    .await?;
    assert_eq!(memory.body(edited.id).as_deref(), Some("supper"));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_slow_write_does_not_leave_old_text_behind() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let message = friends.send(&user(1), "dinner").await?;

    *memory.0.edit_while_indexing.lock().unwrap() = Some((message.id, "lunch".into()));
    laravel::queue::dispatch(IndexMessages {
        message_ids: vec![message.id],
    })
    .await?;

    assert_eq!(memory.body(message.id).as_deref(), Some("lunch"));

    Ok(())
}

#[laravel::test(app = encrypted)]
async fn encrypted_messages_never_reach_the_engine() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let secret = friends.send(&user(1), "secret dinner").await?;
    assert!(memory.ids().is_empty());

    // One from before encryption was on leaves once an edit encrypts it.
    Message::query()
        .filter(Message::id.eq(secret.id))
        .update()
        .body("old dinner")
        .is_encrypted(false)
        .await?;
    laravel::queue::dispatch(IndexAllMessages::default()).await?;
    assert_eq!(memory.ids(), [secret.id]);

    let mut plain = Message::find(secret.id).await?.unwrap();
    plain.edit(&user(1), "new dinner").await?;
    assert!(memory.ids().is_empty());

    Ok(())
}

#[laravel::test(app = create)]
async fn the_database_answers_while_the_engine_is_down() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let first = friends.send(&user(1), "dinner one").await?;

    memory.set(|inner| &inner.down, true);
    let second = friends.send(&user(1), "dinner two").await?;
    let found = search_messages(&user(2), MessageSearch::new("dinner").limit(1)).await?;
    assert_eq!(ids(&found), [second.id]);

    // The engine comes back between two pages.
    memory.set(|inner| &inner.down, false);
    let found = search_messages(&user(2), MessageSearch::new("dinner").before(second.id)).await?;
    assert_eq!(ids(&found), [first.id]);

    Ok(())
}

#[laravel::test(app = create)]
async fn an_engine_can_refuse_searches_while_it_is_down(app: Application) -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    friends.send(&user(1), "dinner").await?;
    memory.set(|inner| &inner.down, true);
    memory.set(|inner| &inner.refuses, true);

    let error = search_messages(&user(1), MessageSearch::new("dinner"))
        .await
        .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ChatError>(),
        Some(ChatError::SearchUnavailable)
    ));

    app.get("/api/chat/messages/search?q=dinner")
        .header("x-user", "1")
        .await
        .assert_status(503);

    Ok(())
}

#[laravel::test(app = switched_off)]
async fn switched_off_the_engine_is_kept_up_to_date_but_not_asked() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let sent = friends.send(&user(1), "dinner").await?;

    let found = search_messages(&user(2), MessageSearch::new("dinner")).await?;
    assert_eq!(ids(&found), [sent.id]);
    assert!(memory.queries().is_empty());
    assert_eq!(memory.ids(), [sent.id]);

    Ok(())
}

#[laravel::test(app = create)]
async fn every_message_can_be_indexed_again() -> laravel::Result<()> {
    let memory = memory().await?;
    let mut friends = group(&[1, 2]).await?;
    let mut sent = Vec::new();
    for number in 0..7 {
        sent.push(friends.send(&user(1), format!("dinner {number}")).await?);
    }
    let stale = memory.0.documents.lock().unwrap()[&sent[3].id].clone();
    sent[3].unsend(&user(1)).await?;

    // It lost everything but a message that was unsent since.
    memory.forget_everything();
    memory.index(&[stale]).await?;
    let expected: Vec<i64> = [0, 1, 2, 4, 5, 6].map(|index: usize| sent[index].id).into();

    for batch_size in [1, 3, 7, 500] {
        laravel::queue::dispatch(IndexAllMessages::default().batch_size(batch_size)).await?;
        assert_eq!(memory.ids(), expected);
        memory.forget_everything();
    }

    // Going on from a message leaves it and the newer ones alone.
    laravel::queue::dispatch(IndexAllMessages {
        before_id: Some(sent[2].id),
        ..IndexAllMessages::default()
    })
    .await?;
    assert_eq!(memory.ids(), expected[..2]);

    Ok(())
}

/// What Bob (2) finds with `search` when `meanwhile` happens after the engine
/// got his question and before it answers.
async fn found_while(
    memory: &Memory,
    search: MessageSearch,
    meanwhile: impl Future<Output = laravel::Result<()>>,
) -> laravel::Result<Vec<String>> {
    memory.set(|inner| &inner.slow, true);
    let bob = user(2);
    let (found, happened) = tokio::join!(search_messages(&bob, search), async {
        memory.0.asked.notified().await;
        let happened = meanwhile.await;
        memory.set(|inner| &inner.slow, false);
        memory.0.go_on.notify_one();
        happened
    });
    happened?;

    Ok(found?.into_iter().map(|message| message.body).collect())
}

/// Searches one conversation and all of them, with the engine answering and
/// with the database answering for one that fails late.
const WAYS: [(bool, bool); 4] = [(true, false), (false, false), (true, true), (false, true)];

/// A group of Alice (1) and Bob (2), who cleared it, and Bob's search for
/// what was said since.
async fn searched_group(scoped: bool) -> laravel::Result<(Conversation, MessageSearch)> {
    let mut group = group(&[1, 2]).await?;
    group.send(&user(1), "sentinel cleared").await?;
    group.clear(&user(2)).await?;
    group.send(&user(1), "sentinel before").await?;

    let search = MessageSearch::new("sentinel");
    let search = if scoped {
        search.in_conversation(group.id)
    } else {
        search
    };

    Ok((group, search))
}

#[laravel::test(app = create)]
async fn someone_removed_during_a_search_finds_nothing_there() -> laravel::Result<()> {
    let memory = memory().await?;
    memory.set(|inner| &inner.careless, true);
    let mut found = Vec::new();

    for (scoped, fails) in WAYS {
        let (mut group, search) = searched_group(scoped).await?;
        found.push(
            found_while(&memory, search, async {
                group.remove_participants(&[user(2)]).await?;
                group.send(&user(1), "sentinel after").await?;
                memory.set(|inner| &inner.down, fails);
                Ok(())
            })
            .await?,
        );
        memory.set(|inner| &inner.down, false);
    }
    assert_eq!(found, [const { Vec::<String>::new() }; 4]);

    Ok(())
}

#[laravel::test(app = create)]
async fn someone_added_back_during_a_search_finds_only_what_is_new() -> laravel::Result<()> {
    let memory = memory().await?;
    memory.set(|inner| &inner.careless, true);

    for (scoped, fails) in WAYS {
        let (mut group, search) = searched_group(scoped).await?;
        let found = found_while(&memory, search, async {
            group.remove_participants(&[user(2)]).await?;
            group.send(&user(1), "sentinel away").await?;
            group.add_participants(&[user(2)]).await?;
            group.send(&user(1), "sentinel back").await?;
            memory.set(|inner| &inner.down, fails);
            Ok(())
        });
        assert_eq!(found.await?, ["sentinel back"], "{scoped} {fails}");
        memory.set(|inner| &inner.down, false);
        group.remove_participants(&[user(2)]).await?;
    }

    Ok(())
}

#[laravel::test(app = create)]
async fn a_member_finds_what_is_sent_during_a_search() -> laravel::Result<()> {
    let memory = memory().await?;
    memory.set(|inner| &inner.careless, true);

    for (scoped, fails) in WAYS {
        let (mut group, search) = searched_group(scoped).await?;
        let found = found_while(&memory, search, async {
            group.send(&user(1), "sentinel after").await?;
            memory.set(|inner| &inner.down, fails);
            Ok(())
        });
        assert_eq!(
            found.await?,
            ["sentinel after", "sentinel before"],
            "{scoped} {fails}"
        );
        memory.set(|inner| &inner.down, false);
        group.remove_participants(&[user(2)]).await?;
    }

    Ok(())
}
