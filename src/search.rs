//! Searching message bodies.
//!
//! On PostgreSQL, search uses the full-text index that the migrations add,
//! with web-search syntax: `"exact phrase"`, `or`, and `-word` to leave a
//! word out. MySQL and MariaDB use their own full-text index, and every word
//! must match. SQLite has no full-text index here, so it falls back to
//! matching messages that contain every word, ignoring ASCII case, which
//! reads every message the person can see and suits small apps and tests.
//!
//! Encrypted bodies (`CHAT_ENCRYPT_MESSAGES`) are ciphertext in the
//! database, so search can't match them and leaves them out. Messages
//! stored before encryption was turned on stay searchable.
//!
//! An application can search with an engine of its own instead: see
//! [`MessageSearchEngine`]. The database then still decides who may see
//! each result, and answers when the engine can't.

mod engine;
#[cfg(feature = "laravel-search")]
mod framework;
mod indexing;

use laravel::db::{self, Condition, Driver};

use crate::models::{Conversation, Message, MessagePage, Participant};
use crate::tables::{self, prefixed};
use crate::{ChatConfig, ChatError, Messageable, ParticipantRef};

pub use engine::{
    EngineQuery, MessageDocument, MessageSearchEngine, OnSearchError, RegistersMessageSearchEngine,
    SearchScope,
};
pub(crate) use engine::{RegisteredEngine, check_engine};
#[cfg(feature = "laravel-search")]
pub use framework::LaravelSearch;
pub use indexing::{IndexAllMessages, IndexMessages};
pub(crate) use indexing::{
    changed as messages_changed, on_message_edited, on_message_removed, on_message_sent,
    on_message_unsent,
};

/// The most words a search matches on MySQL and SQLite; later words are
/// ignored.
const MAX_WORDS: usize = 16;

/// How long a word is in InnoDB's full-text index, in characters. These are
/// the defaults of `innodb_ft_min_token_size` and `innodb_ft_max_token_size`.
const INNODB_WORD: std::ops::RangeInclusive<usize> = 3..=84;

/// The words InnoDB leaves out of a full-text index by default, from
/// `information_schema.innodb_ft_default_stopword`.
const INNODB_STOPWORDS: [&str; 35] = [
    "a", "about", "an", "are", "as", "at", "be", "by", "com", "de", "en", "for", "from", "how",
    "i", "in", "is", "it", "la", "of", "on", "or", "that", "the", "this", "to", "was", "what",
    "when", "where", "who", "will", "with", "und", "www",
];

/// What to search for, and where: every conversation the person is in, or
/// one. Results come newest first; pass the last id to
/// [`before`](Self::before) for the next page.
///
/// ```ignore
/// let hits = search_messages(&alice, MessageSearch::new("dinner friday").limit(20)).await?;
/// ```
#[derive(Clone, Debug)]
pub struct MessageSearch {
    terms: String,
    conversation_id: Option<i64>,
    before: Option<i64>,
    limit: u64,
}

impl MessageSearch {
    /// Searches for `terms` in every conversation the person is in, 25 at a time.
    pub fn new(terms: impl Into<String>) -> Self {
        Self {
            terms: terms.into(),
            conversation_id: None,
            before: None,
            limit: 25,
        }
    }

    /// Searches only this conversation.
    pub fn in_conversation(mut self, conversation_id: i64) -> Self {
        self.conversation_id = Some(conversation_id);
        self
    }

    /// Only messages older than this one.
    pub fn before(mut self, message_id: i64) -> Self {
        self.before = Some(message_id);
        self
    }

    /// At most this many messages.
    pub fn limit(mut self, limit: u64) -> Self {
        self.limit = limit;
        self
    }
}

/// The messages `who` can see whose body matches the search, newest first.
///
/// It leaves out conversations `who` is not in, messages from before they
/// cleared a conversation, messages they deleted for themselves, unsent
/// messages, and encrypted messages. Searching a conversation `who` is not
/// in is a [`ChatError::NotAParticipant`]; blank terms are a
/// [`ChatError::EmptySearch`].
///
/// With a [`MessageSearchEngine`] registered and `CHAT_SEARCH_WITH_ENGINE`
/// on, the engine finds the messages. If it fails, the database does, or the
/// search fails with [`ChatError::SearchUnavailable`], as the engine's
/// [`on_error`](MessageSearchEngine::on_error) says.
pub async fn search_messages(
    who: &impl Messageable,
    mut search: MessageSearch,
) -> laravel::Result<Vec<Message>> {
    let terms = crate::text::without_nul(std::mem::take(&mut search.terms));
    let terms = terms.trim();

    if terms.is_empty() {
        return Err(ChatError::EmptySearch.into());
    }

    let me = who.participant_ref();

    let mut condition = Message::unsent_at.is_null()
        & Message::is_encrypted.eq(false)
        & Message::id.is_not_in(Message::deleted_ids_for(&me));

    condition &= match search.conversation_id {
        Some(conversation_id) => {
            let participant = Participant::query()
                .filter(Participant::conversation_id.eq(conversation_id) & Participant::of(&me))
                .first()
                .await?
                .ok_or_else(|| ChatError::NotAParticipant(me.key()))?;

            visible_in(&participant)
        }
        None => visible_everywhere(who).await?,
    };

    if let Some(found) = search_with_engine(&me, terms, &search, &condition).await? {
        return Ok(found);
    }

    if let Some(before) = search.before {
        condition &= Message::id.lt(before);
    }

    condition &= matching(terms)?;

    let found = Message::query().filter(condition).limit(search.limit);
    let mut messages = match tables::connection()?.driver() {
        Driver::Postgres => newest_first_postgres(found, matching(terms)?, &search).await?,
        _ => found.order_by(Message::id.desc()).get().await?,
    };

    // Encrypted messages are left out above, but decrypting keeps this
    // query in line with every other read path.
    Message::decrypt_all(&mut messages)?;

    Ok(messages)
}

/// What the application's engine finds among the messages that are
/// `visible`, or `None` when the database should search: there is no engine,
/// it is switched off, or it failed and leaves searches to the database then.
async fn search_with_engine(
    me: &ParticipantRef,
    terms: &str,
    search: &MessageSearch,
    visible: &Condition,
) -> laravel::Result<Option<Vec<Message>>> {
    if !laravel::config().section::<ChatConfig>().search_with_engine {
        return Ok(None);
    }
    let Some(engine) = engine::registered().await? else {
        return Ok(None);
    };

    let query = EngineQuery {
        terms: terms.to_owned(),
        who: me.clone(),
        conversations: engine::scopes(me, search.conversation_id).await?,
        before: search.before,
        limit: search.limit,
    };

    match engine::search(engine.as_ref(), query, visible).await? {
        Ok(mut messages) => {
            Message::decrypt_all(&mut messages)?;
            Ok(Some(messages))
        }
        Err(error) => {
            laravel::report(error);
            match engine.on_error() {
                OnSearchError::UseDatabase => Ok(None),
                OnSearchError::Refuse => Err(ChatError::SearchUnavailable.into()),
            }
        }
    }
}

/// How many of the newest messages PostgreSQL looks through, step by step.
/// Only a common word gets past the first step.
const RECENT_WINDOWS: [u64; 3] = [2_000, 20_000, 200_000];

/// A word in at least this many messages is common.
const COMMON: u64 = 10_000;

/// Runs a search on PostgreSQL, newest first.
///
/// Left to itself, PostgreSQL walks back from the newest message until it
/// has a page of matches. That is quick for common words, but for a rare one
/// it reads the whole table. The full-text index is the reverse: quick for
/// rare words, slow when it has to sort a million matches. So this looks at
/// the newest messages first, which often fills the page. If not, it counts
/// matches up to [`COMMON`]. With fewer, the index finds them all. With
/// more, it goes on looking at the newest messages, ten times as many at a
/// time, and uses the index only when those don't fill the page either.
async fn newest_first_postgres(
    found: db::Builder<Message>,
    matching: Condition,
    search: &MessageSearch,
) -> laravel::Result<Vec<Message>> {
    tables::transaction(async |tx| {
        // Plan for the words given. A plan PostgreSQL reuses for any words
        // can't tell rare ones from common ones.
        tx.query("set local plan_cache_mode = force_custom_plan")
            .statement()
            .await?;

        let mut scope = Message::query();
        if let Some(conversation_id) = search.conversation_id {
            scope = scope.filter(Message::conversation_id.eq(conversation_id));
        }
        if let Some(before) = search.before {
            scope = scope.filter(Message::id.lt(before));
        }

        for window in RECENT_WINDOWS {
            let oldest = scope
                .clone()
                .order_by(Message::id.desc())
                .offset(window)
                .limit(1)
                .pluck(Message::id)
                .await?
                .pop();
            let recent = match oldest {
                Some(id) => found.clone().filter(Message::id.gt(id)),
                None => found.clone(),
            }
            .order_by(Message::id.desc())
            .get()
            .await?;

            // Without an older message, that was all of them.
            if oldest.is_none() || recent.len() as u64 >= search.limit {
                return Ok(recent);
            }

            if window == RECENT_WINDOWS[0] {
                // Skipping all but one of them saves sending them here.
                let common = Message::query()
                    .filter(matching.clone())
                    .offset(COMMON - 1)
                    .limit(1)
                    .pluck(Message::id)
                    .await?;
                if common.is_empty() {
                    break;
                }
            }
        }

        // Ordering by an expression keeps the primary key from being walked
        // for the order, which leaves the ways that find the matches first.
        found
            .order_by(db::raw!(prefixed!("messages.id + 0")).desc())
            .get()
            .await
    })
    .await
}

impl Conversation {
    /// The messages in this conversation that `who` can see and whose body
    /// matches `terms`, newest first. See [`search_messages`].
    pub async fn search_messages(
        &self,
        who: &impl Messageable,
        terms: impl Into<String>,
        page: MessagePage,
    ) -> laravel::Result<Vec<Message>> {
        let mut search = MessageSearch::new(terms)
            .in_conversation(self.id)
            .limit(page.limit);

        if let Some(before) = page.before {
            search = search.before(before);
        }

        search_messages(who, search).await
    }
}

/// The messages of one membership's conversation that its member can see.
fn visible_in(participant: &Participant) -> Condition {
    Message::conversation_id.eq(participant.conversation_id)
        & Message::id.gt(participant.cleared_through_message_id.unwrap_or(0))
}

/// The messages of every conversation `who` is in that they can see. The
/// conversations they never cleared go in one subquery; the few they
/// cleared each add their own condition.
async fn visible_everywhere(who: &impl Messageable) -> laravel::Result<Condition> {
    let me = who.participant_ref();

    let never_cleared = tables::table(prefixed!("participants"))
        .select(["conversation_id"])
        .filter(
            db::col("messageable_type").eq(me.kind.as_str())
                & db::col("messageable_id").eq(me.id.as_str())
                & db::col("cleared_through_message_id").is_null(),
        );

    let cleared = Participant::query()
        .filter(Participant::of(who) & Participant::cleared_through_message_id.is_not_null())
        .get()
        .await?;

    let mut visible = vec![Message::conversation_id.is_in(never_cleared)];
    visible.extend(cleared.iter().map(visible_in));

    Ok(db::any(visible))
}

/// The condition that matches `terms` on the default connection's database.
fn matching(terms: &str) -> laravel::Result<Condition> {
    let column = db::col(prefixed!("messages.body"));

    Ok(match tables::connection()?.driver() {
        Driver::Postgres => {
            let config = laravel::config().section::<ChatConfig>().clone();
            let language = config.search_language()?;

            // `<` and `>` read as spaces, since PostgreSQL's parser drops
            // the words after `<script>` or `<style>`. The index the
            // migrations build uses this same expression.
            db::search(
                [db::raw!(concat!(
                    "translate(",
                    prefixed!("messages.body"),
                    ", '<>', '  ')"
                ))],
                terms,
            )
            .language(language)
            .websearch()
            .into()
        }
        Driver::MySql | Driver::MariaDb => {
            let words = MySqlWords::of(terms);
            let contained = words
                .contained
                .into_iter()
                .map(|word| column.clone().contains(word));
            let mut matching: Vec<Condition> = contained.collect();
            if !words.indexed.is_empty() {
                matching.push(db::search([column], words.indexed).boolean().into());
            }

            db::all(matching)
        }
        _ => db::all(
            terms
                .split_whitespace()
                .take(MAX_WORDS)
                .map(|word| column.clone().contains(word)),
        ),
    })
}

/// How to find every word of a search on MySQL and MariaDB.
///
/// In natural language mode one matching word is enough. Boolean mode can
/// require them all, but then a word that isn't in the index, because it is
/// too short or a stopword, matches nothing. So those words stay out of the
/// index search.
#[derive(Debug, PartialEq, Eq)]
struct MySqlWords<'a> {
    /// The words the index has, as a search in boolean mode. Each is a quoted
    /// phrase, so MySQL splits `app.js` as it did for the index, and reads no
    /// operators in it.
    indexed: String,
    /// The words to look for in the body itself.
    contained: Vec<&'a str>,
}

impl<'a> MySqlWords<'a> {
    fn of(terms: &'a str) -> Self {
        let words: Vec<&str> = terms
            .split(|c: char| c.is_whitespace() || c == '"')
            .filter(|word| !word.is_empty())
            .take(MAX_WORDS)
            .collect();
        let mut indexed = String::new();
        let mut contained = Vec::new();

        for word in &words {
            // Punctuation alone has no parts, and is skipped like a stopword.
            let mut parts = word
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|part| !part.is_empty() && !is_innodb_stopword(part))
                .peekable();
            if parts.peek().is_none() {
                continue;
            }
            if parts.any(|part| INNODB_WORD.contains(&part.chars().count())) {
                if !indexed.is_empty() {
                    indexed.push(' ');
                }
                indexed.push_str("+\"");
                indexed.extend(word.chars().map(lowercase));
                indexed.push('"');
            } else {
                contained.push(*word);
            }
        }

        // Nothing but stopwords and punctuation: look for those after all.
        if indexed.is_empty() && contained.is_empty() {
            contained = words;
        }
        // Nothing but quotes.
        if indexed.is_empty() && contained.is_empty() {
            contained.push(terms);
        }

        Self { indexed, contained }
    }
}

/// MySQL lowercases a search itself, but cuts it to the bytes it had before.
/// `Ⱥ` takes one more in lowercase, so the last quote would be lost, which is
/// a syntax error. Letters that would become two characters stay as they are.
fn lowercase(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(lower), None) => lower,
        _ => c,
    }
}

fn is_innodb_stopword(word: &str) -> bool {
    INNODB_STOPWORDS
        .iter()
        .any(|stopword| word.eq_ignore_ascii_case(stopword))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(terms: &str) -> (String, Vec<&str>) {
        let MySqlWords { indexed, contained } = MySqlWords::of(terms);
        (indexed, contained)
    }

    #[test]
    fn mysql_requires_every_word_its_index_has() {
        assert_eq!(
            words("FRIDAY dinner"),
            (r#"+"friday" +"dinner""#.into(), vec![])
        );
        // The index has `app` of `app.js`, and MySQL checks the rest.
        assert_eq!(words("app.js"), (r#"+"app.js""#.into(), vec![]));
        // In lowercase, which MySQL can't cut short.
        assert_eq!(words("-ȺBC"), (r#"+"-ⱥbc""#.into(), vec![]));
        // Operators and quotes are plain text.
        assert_eq!(
            words(r#"-team "next* week" +("#),
            (r#"+"-team" +"next*" +"week""#.into(), vec![])
        );
    }

    #[test]
    fn mysql_looks_elsewhere_for_words_its_index_lacks() {
        // Stopwords don't count, unless there is nothing else.
        assert_eq!(
            words("When is THE dinner?"),
            (r#"+"dinner?""#.into(), vec![])
        );
        assert_eq!(words("who is"), (String::new(), vec!["who", "is"]));
        // Short words do.
        assert_eq!(words("js bundle"), (r#"+"bundle""#.into(), vec!["js"]));
        assert_eq!(words("ok"), (String::new(), vec!["ok"]));
        let long = "x".repeat(85);
        assert_eq!(words(&long), (String::new(), vec![long.as_str()]));
        // Punctuation doesn't, unless there is nothing else.
        assert_eq!(words("50% %"), (String::new(), vec!["50%"]));
        assert_eq!(words("%"), (String::new(), vec!["%"]));
        assert_eq!(words("\""), (String::new(), vec!["\""]));
    }
}
