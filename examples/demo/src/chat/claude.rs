//! Ada's answers from Claude, used when `ANTHROPIC_API_KEY` is set.

use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaContentBlock, BetaEffortLevel, BetaFallbacksParam, BetaMessage, BetaMessageParam, BetaOutputConfig,
    BetaStopReason, BetaTool, BetaToolResultBlockParam, BetaToolUnion, BetaToolUseBlock, MessageCreateParams,
};
use musonza_chat::{BotTurn, ReplyStream, participant_details};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::chat::tools;
use crate::config::services::Anthropic;

/// How many times Ada may go back to Claude with tool results in one answer.
const MAX_TOOL_ROUNDS: usize = 5;

const SYSTEM: &str = "You are Ada, a friendly assistant in the demo app of musonza-chat, a chat \
package for Laravel for Rust. People talk to you in direct messages, or mention @ada in groups. \
Answer in a few sentences of plain text: the chat shows no Markdown. In group conversations each \
message starts with the sender's name. If someone asks what the demo does: messages, edits, \
unsends and reactions show up live for everyone; there are typing indicators, who-is-here \
presence and read receipts; and your own replies stream in as you write them. You have \
tools to search this conversation, to see what the person asking missed since they last \
wrote, and to list pinned messages: use them when a question is about what was said here \
rather than guessing, and say when they find nothing. You only see recent messages \
otherwise.";

/// `search_conversation`'s input.
#[derive(Deserialize, JsonSchema)]
struct SearchInput {
    /// Words to look for in message text, such as "launch checklist".
    query: String,
}

/// The input of tools that take none.
#[derive(Deserialize, JsonSchema)]
struct NoInput {}

fn tools() -> [BetaTool; 3] {
    [
        BetaTool::for_type::<SearchInput>("search_conversation")
            .description("Search this conversation's messages for words. Returns matching messages, oldest first, as [id] Name at HH:MM: text.")
            .eager_input_streaming(true),
        BetaTool::for_type::<NoInput>("catch_up")
            .description("The messages others sent since the person asking last wrote in this conversation, oldest first. Use it to summarize what they missed.")
            .eager_input_streaming(true),
        BetaTool::for_type::<NoInput>("pinned_messages")
            .description("The messages pinned in this conversation.")
            .eager_input_streaming(true),
    ]
}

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

    /// Streams Claude's answer to `turn` into `stream`, running the tools
    /// Claude asks for along the way, and returns the final text. That can
    /// differ from what was streamed when a refusal handed the answer to a
    /// fallback model partway through.
    pub async fn answer(&self, turn: &BotTurn, stream: &mut ReplyStream) -> laravel::Result<String> {
        let messages = transcript(turn).await?;
        let mut params = MessageCreateParams::new(self.model.as_str(), messages, 16000)
            .system(SYSTEM)
            .tools(tools().map(BetaToolUnion::from).to_vec())
            // Chat replies are short and people are waiting: low effort is plenty.
            .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Low))
            // When a safety classifier declines, let the API retry on a fallback model.
            .add_beta("server-side-fallback-2026-07-01")
            .fallbacks(BetaFallbacksParam::Default);

        let mut answer = String::new();

        for round in 0..=MAX_TOOL_ROUNDS {
            if round > 0 && !stream.text().is_empty() {
                stream.push("\n\n").await;
            }
            let mut reply = self.stream_turn(&params, stream).await?;

            let text = final_text(&reply);
            if !text.trim().is_empty() {
                if !answer.is_empty() {
                    answer.push_str("\n\n");
                }
                answer.push_str(text.trim());
            }

            if reply.stop_reason != Some(BetaStopReason::ToolUse) || round == MAX_TOOL_ROUNDS {
                break;
            }

            let mut results = Vec::new();
            for call in reply.tool_uses() {
                results.push(run_tool(turn, call, stream).await);
            }
            keep_last_attempt(&mut reply);
            params = params.add_message(reply).add_message(BetaMessageParam::user(results));
        }

        Ok(answer)
    }

    /// One request, its text streamed into `stream` as it arrives.
    async fn stream_turn(
        &self,
        params: &MessageCreateParams,
        stream: &mut ReplyStream,
    ) -> laravel::Result<BetaMessage> {
        let mut events = self
            .client
            .beta()
            .messages()
            .create_stream(params.clone())
            .accumulate()
            .await
            .map_err(failed)?;

        while let Some(event) = events.try_next().await.map_err(failed)? {
            if let Some(text) = event.text_delta() {
                stream.push(text).await;
            }
        }

        events.final_message().await.map_err(failed)
    }
}

/// Runs one of Ada's tools, saying what she's doing in the chat meanwhile.
async fn run_tool(turn: &BotTurn, call: &BetaToolUseBlock, stream: &mut ReplyStream) -> BetaToolResultBlockParam {
    let found = match call.name.as_str() {
        "search_conversation" => match call.parse_input::<SearchInput>() {
            Ok(input) => {
                stream.status(format!("Searching for “{}”…", input.query)).await;
                tools::search(turn, &input.query).await
            }
            Err(error) => return call.error_result(format!("INVALID_JSON: {error}")),
        },
        "catch_up" => {
            stream.status("Catching up on what you missed…").await;
            tools::catch_up(turn).await
        }
        "pinned_messages" => {
            stream.status("Checking the pinned messages…").await;
            tools::pins(turn).await
        }
        name => return call.error_result(format!("Unknown tool: {name}")),
    };

    match found {
        Ok(found) if found.is_empty() => call.result("No messages."),
        Ok(found) => call.result(found.transcript()),
        Err(error) => {
            laravel::report(error);
            call.error_result("The lookup failed.")
        }
    }
}

/// Drops what came before the last `fallback` block: it came from a model
/// that declined, and the API refuses its tool calls when they're sent back.
/// Empty text blocks go too, which the API also refuses.
fn keep_last_attempt(message: &mut BetaMessage) {
    if let Some(at) = message.content.iter().rposition(|block| block.kind() == "fallback") {
        message.content.drain(..at);
    }
    message
        .content
        .retain(|block| !matches!(block, BetaContentBlock::Text(text) if text.text.is_empty()));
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
