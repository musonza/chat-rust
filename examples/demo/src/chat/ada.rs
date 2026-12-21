use std::time::Duration;

use musonza_chat::{Bot, BotTurn, OutgoingMessage, ParticipantRef};

pub use crate::chat::claude::Claude;

/// Ada's place in conversations. She needs no table or model.
pub fn ada() -> ParticipantRef {
    ParticipantRef::new("bot", 1)
}

/// A demo assistant. She answers every direct message, and in groups when
/// someone writes `@ada`. With `ANTHROPIC_API_KEY` set she answers with
/// Claude, streaming its text as it arrives. Without one she streams a
/// canned answer a word at a time, so the demo runs with no key.
#[derive(Default)]
pub struct Ada {
    claude: Option<Claude>,
}

impl Ada {
    /// Ada with Claude behind her when the app has an API key, canned otherwise.
    pub fn from_config(config: &laravel::config::Config) -> Self {
        Self {
            claude: Claude::from_config(config),
        }
    }

    /// Ada answering with `claude`.
    pub fn with_claude(claude: Claude) -> Self {
        Self { claude: Some(claude) }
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

        if let Some(claude) = &self.claude {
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

        let answer = compose(&turn);
        for word in answer.split_inclusive(' ') {
            stream.push(word).await;
            tokio::time::sleep(Duration::from_millis(45)).await;
        }

        Ok(Some(stream.finish().await))
    }
}

/// A canned answer that shows what the package can do, picked from what
/// was asked. Used when there is no API key.
fn compose(turn: &BotTurn) -> String {
    let asked = turn.message.body.to_lowercase();
    let earlier = turn.transcript().iter().filter(|line| !line.from_bot).count() - 1;

    if asked.contains("help") || asked.contains("what can") {
        return "Here is what this demo shows off. Messages appear live for everyone in the conversation. \
                You can see who else has the conversation open, and who is typing. Hover a message to react, \
                or to edit or unsend one of yours. Read receipts show who has seen what. And my replies, like \
                this one, stream in as I write them, then get saved as one ordinary message."
            .into();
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
