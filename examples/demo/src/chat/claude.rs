//! Ada's answers from Claude, used when `ANTHROPIC_API_KEY` is set.

use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaContentBlock, BetaEffortLevel, BetaFallbacksParam, BetaMessage, BetaMessageParam, BetaOutputConfig,
    MessageCreateParams,
};
use musonza_chat::{BotTurn, ReplyStream, participant_details};

use crate::config::services::Anthropic;

const SYSTEM: &str = "You are Ada, a friendly assistant in the demo app of musonza-chat, a chat \
package for Laravel for Rust. People talk to you in direct messages, or mention @ada in groups. \
Answer in a few sentences of plain text: the chat shows no Markdown. In group conversations each \
message starts with the sender's name. If someone asks what the demo does: messages, edits, \
unsends and reactions show up live for everyone; there are typing indicators, who-is-here \
presence and read receipts; and your own replies stream in as you write them.";

/// Claude, as Ada's model.
#[derive(Clone)]
pub struct Claude {
    client: Client,
    model: String,
}

impl Claude {
    /// Claude through `client`, answering with `model`.
    pub fn new(client: Client, model: impl Into<String>) -> Self {
        Self {
            client,
            model: model.into(),
        }
    }

    /// Claude, if the app has an `ANTHROPIC_API_KEY`.
    pub fn from_config(config: &laravel::config::Config) -> Option<Self> {
        let config = config.get::<Anthropic>()?.clone();
        let key = config.api_key.filter(|key| !key.trim().is_empty())?;

        let client = Client::new(key).map_err(|error| laravel::report(failed(error))).ok()?;

        Some(Self::new(client, config.model))
    }

    /// Streams Claude's answer to `turn` into `stream`, and returns the
    /// final text. That can differ from what was streamed when a refusal
    /// handed the answer to a fallback model partway through.
    pub async fn answer(&self, turn: &BotTurn, stream: &mut ReplyStream) -> laravel::Result<String> {
        let messages = transcript(turn).await?;
        let params = MessageCreateParams::new(self.model.as_str(), messages, 16000)
            .system(SYSTEM)
            // Chat replies are short and people are waiting: low effort is plenty.
            .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Low))
            // When a safety classifier declines, let the API retry on a fallback model.
            .add_beta("server-side-fallback-2026-07-01")
            .fallbacks(BetaFallbacksParam::Default);

        let mut events = self
            .client
            .beta()
            .messages()
            .create_stream(params)
            .accumulate()
            .await
            .map_err(failed)?;

        while let Some(event) = events.try_next().await.map_err(failed)? {
            if let Some(text) = event.text_delta() {
                stream.push(text).await;
            }
        }

        let message = events.final_message().await.map_err(failed)?;

        Ok(final_text(&message))
    }
}

/// The conversation as Claude messages: the bot's lines as the assistant's,
/// everyone else's as the user's, named in groups. Lines in a row from the
/// same side are joined, and the transcript starts with a user turn.
async fn transcript(turn: &BotTurn) -> laravel::Result<Vec<BetaMessageParam>> {
    let lines = turn.transcript();
    let names = participant_details(lines.iter().map(|line| line.sender.clone())).await?;
    let group = !turn.conversation.is_direct();

    let mut turns: Vec<(bool, String)> = Vec::new();
    for line in lines.iter().skip_while(|line| line.from_bot) {
        let text = if group && !line.from_bot {
            let name = names
                .get(&line.sender)
                .and_then(|details| details["name"].as_str())
                .unwrap_or("Someone");
            format!("{name}: {}", line.body)
        } else {
            line.body.clone()
        };

        match turns.last_mut() {
            Some((from_bot, joined)) if *from_bot == line.from_bot => {
                joined.push_str("\n\n");
                joined.push_str(&text);
            }
            _ => turns.push((line.from_bot, text)),
        }
    }

    Ok(turns
        .into_iter()
        .map(|(from_bot, text)| {
            if from_bot {
                BetaMessageParam::assistant(text)
            } else {
                BetaMessageParam::user(text)
            }
        })
        .collect())
}

/// The text after the last `fallback` block, if there is one: anything
/// before it came from a model that declined.
fn final_text(message: &BetaMessage) -> String {
    let start = message
        .content
        .iter()
        .rposition(|block| block.kind() == "fallback")
        .map_or(0, |at| at + 1);

    message.content[start..]
        .iter()
        .filter_map(|block| match block {
            BetaContentBlock::Text(block) => Some(block.text.as_str()),
            _ => None,
        })
        .collect()
}

fn failed(error: impl std::fmt::Display) -> laravel::Error {
    laravel::abort_with(502, format!("Claude request failed: {error}"))
}
