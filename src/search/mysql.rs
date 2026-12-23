//! Message search on MySQL and MariaDB.
//!
//! Their full-text index finds a rare word in milliseconds. For a common one
//! it collects every match on the whole site before it can sort them or leave
//! any out, which takes seconds with a million messages, and fails outright
//! when a few very common words together outgrow
//! `innodb_ft_result_cache_limit`. So a search reads the newest messages
//! first, and asks the index only for the words that are rare.

use std::iter;

use laravel::db::{self, Condition};

use super::{MAX_WORDS, MessageSearch, RECENT_WINDOWS};
use crate::models::Message;
use crate::tables::prefixed;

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

/// How many messages to look at to tell common words from rare ones. They
/// are spread over the table in this many runs.
const SAMPLE: i64 = 2_000;
const SAMPLE_RUNS: i64 = 10;

/// A word in at least this many messages of the sample, 1 in 100, is common.
const COMMON_IN_SAMPLE: u64 = 20;

/// Up to this many messages are read one by one, instead of looking for a
/// common word with the index.
const FEW_MESSAGES: u64 = 20_000;

/// Letters that the database's collations take as equal to two others, but
/// `like` doesn't.
const TWO_LETTERS: [(&str, &str); 3] = [("ss", "ß"), ("ae", "æ"), ("oe", "œ")];

/// Runs a search, newest first. `found` has every condition but the words,
/// and `member` holds for the messages of the conversations it covers.
pub(super) async fn newest_first(
    found: db::Builder<Message>,
    member: Condition,
    terms: &str,
    search: &MessageSearch,
) -> laravel::Result<Vec<Message>> {
    let words = MySqlWords::of(terms);
    let newest = |found: db::Builder<Message>| found.order_by(Message::id.desc());

    // Only words the index doesn't have, so the messages must be read anyway.
    if words.indexed.is_empty() {
        return newest(found.filter(words.in_index(&[]))).get().await;
    }

    let in_text = found.clone().filter(words.in_text(&words.indexed));
    let mut scope = Message::query();
    if let Some(conversation_id) = search.conversation_id {
        scope = scope.filter(Message::conversation_id.eq(conversation_id));
    }
    if let Some(before) = search.before {
        scope = scope.filter(Message::id.lt(before));
    }

    let [first, further @ ..] = RECENT_WINDOWS;
    if let Some(page) = in_newest(&in_text, &scope, first, search.limit).await? {
        return Ok(page);
    }

    let sample = sample().await?;
    let mut counted = Vec::new();
    for word in &words.indexed {
        let with_word = sample.clone().filter(contains_word(word));
        counted.push((with_word.count().await?, *word));
    }
    // The rarest first.
    counted.sort_by_key(|(count, _)| *count);
    let mut rare = counted.partition_point(|(count, _)| *count < COMMON_IN_SAMPLE);

    if rare == 0 {
        let theirs = scope.clone().filter(member);
        let more = theirs
            .offset(FEW_MESSAGES)
            .limit(1)
            .pluck(Message::id)
            .await?;
        if more.is_empty() {
            // Ordering by an expression keeps the primary key from being
            // walked for the order, past everyone else's messages.
            return in_text
                .order_by(db::raw!(prefixed!("messages.id + 0")).desc())
                .get()
                .await;
        }

        for window in further {
            if let Some(page) = in_newest(&in_text, &scope, window, search.limit).await? {
                return Ok(page);
            }
        }

        // The index has to find one of them after all.
        rare = 1;
    }

    // The index finds the rare words, and the common ones are looked for in
    // the messages that have those.
    let (rare, common): (Vec<_>, Vec<_>) = (
        counted[..rare].iter().map(|(_, word)| *word).collect(),
        counted[rare..].iter().map(|(_, word)| *word).collect(),
    );
    let mut matching = words.in_index(&rare);
    if !common.is_empty() {
        matching &= db::all(common.into_iter().map(contains_word));
    }

    newest(found.filter(matching)).get().await
}

/// A page of what `found` has among the newest `window` messages of `scope`,
/// or `None` when they don't fill it and there are older ones.
async fn in_newest(
    found: &db::Builder<Message>,
    scope: &db::Builder<Message>,
    window: u64,
    limit: u64,
) -> laravel::Result<Option<Vec<Message>>> {
    let oldest: Option<i64> = scope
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

    Ok((oldest.is_none() || recent.len() as u64 >= limit).then_some(recent))
}

/// Messages from all over the table, newest to oldest.
async fn sample() -> laravel::Result<db::Builder<Message>> {
    let newest = Message::query().max(Message::id).await?.unwrap_or(0);
    let oldest = Message::query().min(Message::id).await?.unwrap_or(0);
    let runs = (0..SAMPLE_RUNS).map(|run| {
        let end = newest - (newest - oldest) / SAMPLE_RUNS * run;
        Message::id.gt(end - SAMPLE / SAMPLE_RUNS) & Message::id.le(end)
    });

    Ok(Message::query().filter(db::any(runs)))
}

/// Finds a word in the body itself, as the full-text index would: whole, with
/// any punctuation around it, and equal by the column's collation.
fn contains_word(word: &str) -> Condition {
    // The index search skips what it lacks at the start of a phrase.
    let start = parts(word)
        .find(|part| is_indexed(part))
        .map_or(0, |part| part.as_ptr() as usize - word.as_ptr() as usize);
    let mut word: String = word[start..].chars().map(lowercase).collect();
    for (two, one) in TWO_LETTERS {
        word = word.replace(one, two);
    }

    let spellings = TWO_LETTERS
        .iter()
        .filter(|(two, _)| word.contains(two))
        .map(|(two, one)| word.replace(two, one));

    db::any(iter::once(word.clone()).chain(spellings).map(spelled))
}

fn spelled(word: String) -> Condition {
    let body = db::col(prefixed!("messages.body"));
    let has_parts = db::all(parts(&word).map(|part| body.clone().contains(part)));

    // Everything between words becomes one space, in the body and the word.
    // MariaDB takes time by the square of the length for that, and MySQL
    // gives up on megabytes, so in long messages the parts are enough.
    let between = r"[^\w\p{M}]+";
    let whole = db::raw!(
        "(length(body) > 4000 or concat(' ', regexp_replace(body, {between}, ' '), ' ') \
         like concat('% ', replace(trim(regexp_replace({word}, {between}, ' ')), '_', '!_'), ' %') \
         escape '!')"
    );

    has_parts & whole
}

/// How to find every word of a search on MySQL and MariaDB.
///
/// In natural language mode one matching word is enough. Boolean mode can
/// require them all, but then a word that isn't in the index, because it is
/// too short or a stopword, matches nothing. So those words stay out of the
/// index search.
#[derive(Debug, PartialEq, Eq)]
struct MySqlWords<'a> {
    /// The words the index has.
    indexed: Vec<&'a str>,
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
        let mut indexed = Vec::new();
        let mut contained = Vec::new();

        for word in &words {
            // Punctuation alone has no parts, and is skipped like a stopword.
            let mut parts = parts(word)
                .filter(|part| !is_innodb_stopword(part))
                .peekable();
            if parts.peek().is_none() {
                continue;
            }
            if parts.any(is_indexed) {
                indexed.push(*word);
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

    /// The condition that finds these `words` with the index, and the words
    /// it lacks in the body.
    fn in_index(&self, words: &[&str]) -> Condition {
        let mut matching = self.contained();
        if !words.is_empty() {
            let column = db::col(prefixed!("messages.body"));
            matching.push(db::search([column], phrases(words)).boolean().into());
        }

        db::all(matching)
    }

    /// The condition that finds every word in the body itself.
    fn in_text(&self, words: &[&str]) -> Condition {
        let mut matching = self.contained();
        matching.extend(words.iter().map(|word| contains_word(word)));

        db::all(matching)
    }

    fn contained(&self) -> Vec<Condition> {
        let column = db::col(prefixed!("messages.body"));
        self.contained
            .iter()
            .map(|word| column.clone().contains(*word))
            .collect()
    }
}

/// A search in boolean mode for all of `words`. Each is a quoted phrase, so
/// MySQL splits `app.js` as it did for the index, and reads no operators in
/// it.
fn phrases(words: &[&str]) -> String {
    let phrases: Vec<String> = words
        .iter()
        .map(|word| format!("+\"{}\"", word.chars().map(lowercase).collect::<String>()))
        .collect();
    phrases.join(" ")
}

/// The words the index splits `word` into.
fn parts(word: &str) -> impl Iterator<Item = &str> {
    word.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|part| !part.is_empty())
}

/// Whether the index has this part of a word.
fn is_indexed(part: &str) -> bool {
    INNODB_WORD.contains(&part.chars().count()) && !is_innodb_stopword(part)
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
        (phrases(&indexed), contained)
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
