//! Searching message bodies.
//!
//! On PostgreSQL, search uses the full-text index that the migrations add,
//! with web-search syntax: `"exact phrase"`, `or`, and `-word` to leave a
//! word out. MySQL and MariaDB use their own full-text index in natural
//! language mode. SQLite has no full-text index here, so it falls back to
//! matching messages that contain every word, ignoring ASCII case, which
//! reads every message the person can see and suits small apps and tests.
//!
//! Encrypted bodies (`CHAT_ENCRYPT_MESSAGES`) are ciphertext in the
//! database, so search can't match them and leaves them out. Messages
//! stored before encryption was turned on stay searchable.

use laravel::db::{self, Condition, Driver};

use crate::models::{Conversation, Message, MessagePage, Participant};
use crate::{ChatConfig, ChatError, Messageable};

/// The most words the SQLite fallback matches; later words are ignored.
const MAX_FALLBACK_WORDS: usize = 16;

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
pub async fn search_messages(
    who: &impl Messageable,
    search: MessageSearch,
) -> laravel::Result<Vec<Message>> {
    let terms = crate::text::without_nul(search.terms);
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

    if let Some(before) = search.before {
        condition &= Message::id.lt(before);
    }

    condition &= matching(terms)?;

    let mut messages = Message::query()
        .filter(condition)
        .order_by(Message::id.desc())
        .limit(search.limit)
        .get()
        .await?;

    // Encrypted messages are left out above, but decrypting keeps this
    // query in line with every other read path.
    Message::decrypt_all(&mut messages)?;

    Ok(messages)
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

    let never_cleared = db::table("chat_participants")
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
    let column = db::col("chat_messages.body");

    Ok(match db::default_connection()?.driver() {
        Driver::Postgres => {
            let config = laravel::config().section::<ChatConfig>().clone();
            let language = config.search_language()?;

            // `<` and `>` read as spaces, since PostgreSQL's parser drops
            // the words after `<script>` or `<style>`. The index the
            // migrations build uses this same expression.
            db::search(
                [db::raw!("translate(chat_messages.body, '<>', '  ')")],
                terms,
            )
            .language(language)
            .websearch()
            .into()
        }
        Driver::MySql | Driver::MariaDb => db::search([column], terms).into(),
        _ => db::all(
            terms
                .split_whitespace()
                .take(MAX_FALLBACK_WORDS)
                .map(|word| column.clone().contains(word)),
        ),
    })
}
