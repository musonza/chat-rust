//! What Ada can look up for whoever asked her: a search of the
//! conversation, what they missed since they last wrote, and the pinned
//! messages. Each works as the asker, so Ada never shows someone a message
//! they couldn't see themselves (from before they joined or cleared the
//! conversation, or one they deleted for themselves).
//!
//! Claude calls these as tools; without an API key, Ada's canned answers
//! use them directly.

use musonza_chat::{BotTurn, Message, MessagePage, ParticipantRef, participant_details};

/// The most messages one lookup returns.
const LIMIT: u64 = 50;

/// What a lookup found, ready to show or to hand to a model.
pub struct Found {
    /// Who wrote each message, by name, with the messages oldest first.
    pub lines: Vec<(String, Message)>,
}

impl Found {
    async fn of(mut messages: Vec<Message>) -> laravel::Result<Self> {
        messages.sort_by_key(|m| m.id);
        let names = participant_details(messages.iter().map(Message::sender)).await?;
        let lines = messages
            .into_iter()
            .map(|message| {
                let name = names
                    .get(&message.sender())
                    .and_then(|details| details["name"].as_str())
                    .unwrap_or("Someone")
                    .to_owned();
                (name, message)
            })
            .collect();

        Ok(Self { lines })
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// One line per message, "[id] Name at 14:05: text", for a model.
    pub fn transcript(&self) -> String {
        self.lines
            .iter()
            .map(|(name, message)| {
                let body = if message.body.is_empty() {
                    "(sent a file)"
                } else {
                    &message.body
                };
                format!(
                    "[{}] {name} at {}: {body}",
                    message.id,
                    message.created_at.strftime("%H:%M")
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Messages in the conversation that match `query`, as the asker can see
/// them, leaving out the question itself.
pub async fn search(turn: &BotTurn, query: &str) -> laravel::Result<Found> {
    let asker = turn.message.sender();
    let hits = turn
        .conversation
        .search_messages(&asker, query, MessagePage::before(turn.message.id, LIMIT))
        .await?;

    Found::of(hits).await
}

/// What others wrote since the asker last wrote here, before the question.
/// If they haven't written before, the conversation's latest messages.
pub async fn catch_up(turn: &BotTurn) -> laravel::Result<Found> {
    let asker = turn.message.sender();
    let asked = turn.message.id;
    let page = MessagePage::before(asked, 100);
    let visible = turn.conversation.messages_for(&asker, page).await?;

    let since = visible
        .iter()
        .filter(|m| m.sender() == asker)
        .map(|m| m.id)
        .max()
        .unwrap_or(0);
    let missed: Vec<Message> = visible
        .into_iter()
        .filter(|m| m.id > since && m.sender() != asker && !m.is_unsent())
        .take(LIMIT as usize)
        .collect();

    Found::of(missed).await
}

/// The conversation's pinned messages.
pub async fn pins(turn: &BotTurn) -> laravel::Result<Found> {
    let asker: ParticipantRef = turn.message.sender();
    let pinned = turn
        .conversation
        .pinned_messages(&asker, MessagePage::latest(25))
        .await?;

    Found::of(pinned).await
}
