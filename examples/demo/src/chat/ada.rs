use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use laravel::rate_limit::{self, Limit};
use musonza_chat::{Bot, BotTurn, OutgoingMessage, ParticipantRef};

pub use crate::chat::claude::Claude;
use crate::chat::tools::{self, Found};
use crate::config::services::{Anthropic, Demo};
use crate::models::User;

/// Ada's place in conversations. She needs no table or model.
pub fn ada() -> ParticipantRef {
    ParticipantRef::new("bot", 1)
}

/// Her canned answer to "what can you do?".
pub(super) const HELP: &str = "Here is what this demo shows off. Messages appear live for everyone in the conversation. \
     You can see who is online, when people were last seen, who has the conversation open, \
     and who is typing. Hover a message, or tap the ⋯ beside it, to react, or to edit or \
     unsend one of yours. Read receipts show who has seen what. And my replies, like this \
     one, stream in as I write them, then get saved as one ordinary message. Ask me to \
     \"find\" something, to \"catch me up\", or what's pinned, and I'll look it up.";

/// A demo assistant. She answers every direct message, and in groups when
/// someone writes `@ada`. With `ANTHROPIC_API_KEY` set she answers with
/// Claude, streaming its text as it arrives, and Claude can search the
/// conversation, catch the asker up and list pinned messages with her
/// tools. Without a key she streams a canned answer a word at a time,
/// using the same tools when asked to search, summarize or list pins, so
/// the demo runs with no key.
///
/// `ADA_HOURLY_LIMIT` caps how many answers in an hour come from Claude;
/// past it she gives canned answers until the hour rolls on.
#[derive(Default)]
pub struct Ada {
    claude: Option<Claude>,
    budget: Budget,
}

/// How many Claude answers Ada may give in any hour. The count lives in
/// the process that runs bot replies (the queue worker), which is enough
/// to keep a public demo's API bill bounded.
#[derive(Default)]
struct Budget {
    /// `0` means no limit.
    per_hour: u64,
    spent: Mutex<VecDeque<Instant>>,
}

impl Budget {
    /// Takes one answer from the budget, or says there is none left.
    fn take(&self) -> bool {
        if self.per_hour == 0 {
            return true;
        }

        let mut spent = self.spent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        while spent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= Duration::from_secs(3600))
        {
            spent.pop_front();
        }
        if spent.len() as u64 >= self.per_hour {
            return false;
        }
        spent.push_back(now);
        true
    }
}

impl Ada {
    /// Ada with Claude behind her when the app has an API key, canned otherwise.
    pub fn from_config(config: &laravel::config::Config) -> Self {
        let per_hour = config.get::<Anthropic>().map_or(0, |anthropic| anthropic.hourly_limit);
        Self {
            claude: Claude::from_config(config),
            budget: Budget {
                per_hour,
                ..Budget::default()
            },
        }
    }

    /// Ada answering with `claude`.
    pub fn with_claude(claude: Claude) -> Self {
        Self {
            claude: Some(claude),
            budget: Budget::default(),
        }
    }

    /// Lets at most `per_hour` answers an hour come from Claude; `0` means
    /// no limit.
    pub fn hourly_limit(mut self, per_hour: u64) -> Self {
        self.budget.per_hour = per_hour;
        self
    }
}

impl Bot for Ada {
    fn participant(&self) -> ParticipantRef {
        ada()
    }

    fn handle(&self) -> Option<&str> {
        Some("ada")
    }

    async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
        let mut stream = turn.stream().await;
        stream.status("Thinking…").await;

        let limit = match &self.claude {
            None => None,
            Some(_) if !copy_has_answers_left(&turn).await? => Some("Your copy of the demo has used its answers from"),
            Some(_) if !self.budget.take() => Some("I've hit this demo's hourly limit for"),
            Some(_) => None,
        };
        let claude = self.claude.as_ref().filter(|_| limit.is_none());
        if let Some(claude) = claude {
            let answer = match claude.answer(&turn, &mut stream).await {
                Ok(answer) => answer,
                // Say so in the chat rather than retrying: a bad key or an
                // outage won't fix itself in the seconds between retries.
                Err(error) => {
                    laravel::report(error);
                    String::new()
                }
            };
            stream.finish().await;

            let answer = if answer.trim().is_empty() {
                "Sorry, I couldn't get an answer from Claude just now. The app's log has the details.".to_owned()
            } else {
                answer
            };

            return Ok(Some(OutgoingMessage::text(answer)));
        }

        tokio::time::sleep(Duration::from_millis(600)).await;

        let mut answer = match look_up(&turn, &mut stream).await {
            Some(answer) => answer,
            None => compose(&turn),
        };
        if let Some(limit) = limit {
            answer.insert_str(0, &format!("({limit} Claude, so here's my canned answer.) "));
        }
        for word in answer.split_inclusive(' ') {
            stream.push(word).await;
            tokio::time::sleep(Duration::from_millis(45)).await;
        }

        Ok(Some(stream.finish().await))
    }
}

/// Takes one of the day's answers from Claude for the asker's private copy of
/// the demo, or says there is none left. The shared people have no such limit.
async fn copy_has_answers_left(turn: &BotTurn) -> laravel::Result<bool> {
    let per_copy = laravel::config().section::<Demo>().claude_per_copy;
    if per_copy == 0 {
        return Ok(true);
    }
    let asker = User::find(turn.message.sender().id.parse::<u64>()?).await?;
    let Some(copy_id) = asker.and_then(|user| user.demo_copy_id) else {
        return Ok(true);
    };

    let key = format!("claude-for-copy:{copy_id}");
    Ok(rate_limit::attempt(&key, Limit::per_day(per_copy)).await?.is_ok())
}

/// A canned answer from one of Ada's tools, when the question asks for a
/// search ("find …", "search for …"), a catch-up ("summarize", "what did I
/// miss") or the pins. Used when there is no API key.
async fn look_up(turn: &BotTurn, stream: &mut musonza_chat::ReplyStream) -> Option<String> {
    let asked = turn.message.body.to_lowercase();
    let asked = asked.replace("@ada", "");
    let asked = asked.trim();

    let (found, intro) = if let Some(query) = ["search for ", "search ", "find "]
        .iter()
        .find_map(|verb| {
            asked
                .split_once(verb)
                .map(|(_, rest)| rest.trim_matches(|c: char| !c.is_alphanumeric()))
        })
        .filter(|query| !query.is_empty())
    {
        stream.status(format!("Searching for “{query}”…")).await;
        let found = tools::search(turn, query).await;
        (found, format!("Messages mentioning “{query}”"))
    } else if ["summar", "miss", "catch me up", "catch up"]
        .iter()
        .any(|w| asked.contains(w))
    {
        stream.status("Catching up on what you missed…").await;
        (tools::catch_up(turn).await, "Since you last wrote".to_owned())
    } else if asked.contains("pinned") || asked.contains("pins") {
        stream.status("Checking the pinned messages…").await;
        (tools::pins(turn).await, "Pinned here".to_owned())
    } else {
        return None;
    };

    Some(match found {
        Ok(found) => canned_summary(&found, &intro),
        Err(error) => {
            laravel::report(error);
            "Sorry, that lookup failed. The app's log has the details.".to_owned()
        }
    })
}

/// Who wrote how much, and the last few messages, in plain sentences.
fn canned_summary(found: &Found, intro: &str) -> String {
    if found.is_empty() {
        return format!("{intro}: nothing. (I'm the canned demo bot; with an API key, Claude would read these too.)");
    }

    let mut counts: Vec<(&str, usize)> = Vec::new();
    for (name, _) in &found.lines {
        match counts.iter_mut().find(|(who, _)| who == name) {
            Some((_, count)) => *count += 1,
            None => counts.push((name, 1)),
        }
    }
    let who = counts
        .iter()
        .map(|(name, count)| format!("{name} ({count})"))
        .collect::<Vec<_>>()
        .join(", ");

    let latest = found
        .lines
        .iter()
        .rev()
        .take(3)
        .rev()
        .map(|(name, message)| {
            let body: String = message.body.chars().take(80).collect();
            let body = if body.is_empty() { "a file".to_owned() } else { body };
            format!("{name}: \"{body}\"")
        })
        .collect::<Vec<_>>()
        .join("; ");

    let total = found.lines.len();
    format!(
        "{intro}: {total} message{} from {who}. Latest: {latest}. (I'm the canned demo bot; with an API key, Claude would summarize these for you.)",
        if total == 1 { "" } else { "s" }
    )
}

/// A canned answer that shows what the package can do, picked from what
/// was asked. Used when there is no API key.
fn compose(turn: &BotTurn) -> String {
    let asked = turn.message.body.to_lowercase();
    let earlier = turn.transcript().iter().filter(|line| !line.from_bot).count() - 1;

    if asked.contains("help") || asked.contains("what can") {
        return HELP.into();
    }

    if asked.contains("stream") {
        return "Streaming works like this: my job calls turn.stream(), pushes text as it is written, and \
                returns the finished stream. Your browser gets BotReplyStarted, then BotReplyDelta events, \
                then BotReplyEnded with the saved message. Nothing touches the database until the end."
            .into();
    }

    if asked.contains("hello") || asked.contains("hi") {
        return format!(
            "Hello! I'm Ada, a demo bot built on musonza-chat. Ask me for help to see what this app can do. \
             You've sent {earlier} message{} before this one in our recent history.",
            if earlier == 1 { "" } else { "s" }
        );
    }

    format!(
        "You said: \"{}\". I'm a canned demo bot, so I can't really answer, but a real model would get the \
         same transcript I did: the last {} messages, each marked as mine or yours. Ask me about streaming, \
         or for help.",
        turn.message.body.trim(),
        turn.history.len()
    )
}
