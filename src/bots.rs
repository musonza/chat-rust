//! Bots: participants whose replies come from code, such as an AI model.
//!
//! In the PHP package a bot was any model with the `Messageable` trait, and
//! the application had to watch for messages and answer by hand. Here a bot
//! is a [`Bot`] you register once; the package notices messages that are meant
//! for it and sends its reply as a queued job, so a slow model never holds up
//! the request that sent the message.
//!
//! ```ignore
//! struct Helper;
//!
//! impl Bot for Helper {
//!     fn participant(&self) -> ParticipantRef {
//!         ParticipantRef::new("bot", 1)
//!     }
//!
//!     fn handle(&self) -> Option<&str> {
//!         Some("helper")
//!     }
//!
//!     async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
//!         Ok(Some(format!("You said: {}", turn.message.body).into()))
//!     }
//! }
//!
//! // src/app.rs
//! .with_services(|app| {
//!     app.chat_bots().add(Helper);
//! })
//! ```
//!
//! # Streaming
//!
//! A bot backed by a language model can show its answer as it is written.
//! Call [`BotTurn::stream`], push text as the model produces it, and return
//! [`ReplyStream::finish`]:
//!
//! ```ignore
//! async fn reply(&self, turn: BotTurn) -> laravel::Result<Option<OutgoingMessage>> {
//!     let mut stream = turn.stream().await;
//!     let mut tokens = self.model.stream(turn.transcript()).await?;
//!
//!     while let Some(token) = tokens.next().await {
//!         stream.push(token?).await;
//!     }
//!
//!     Ok(Some(stream.finish().await))
//! }
//! ```
//!
//! The text goes out on the conversation's channel as `BotReplyStarted`,
//! `BotReplyDelta` and `BotReplyStatus`, and `BotReplyEnded` follows once
//! the reply is saved (or abandoned). Nothing is written to the database
//! until the end, and every member gets the same stream.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use laravel::container::{Inject, Registrar};
use laravel::event::Event;
use laravel::queue::{Queueable, job};
use serde::Serialize;

use crate::events::MessageSent;
use crate::models::{Conversation, Message, MessagePage, Participant};
use crate::{Messageable, OutgoingMessage, ParticipantRef};

/// A participant whose messages come from code.
///
/// Add the bot to conversations like anyone else, with
/// [`Conversation::add_participants`] or
/// [`Conversation::find_or_start_direct`]. When someone sends a message in a
/// conversation the bot is in, [`should_reply`](Self::should_reply) decides
/// whether it answers, and [`reply`](Self::reply) runs on the queue.
pub trait Bot: Send + Sync + 'static {
    /// Who the bot is in conversations, such as `ParticipantRef::new("bot", 1)`.
    /// The bot needs no model or table of its own.
    fn participant(&self) -> ParticipantRef;

    /// The name people mention the bot by in groups, without the `@`.
    fn handle(&self) -> Option<&str> {
        None
    }

    /// How many earlier messages [`BotTurn::history`] holds. Defaults to 20.
    fn history_limit(&self) -> u64 {
        20
    }

    /// Whether the bot answers this message. Runs while the message is being
    /// sent, so keep it cheap. By default a bot answers every message in a
    /// direct conversation, and in groups only messages that mention its
    /// [`handle`](Self::handle).
    fn should_reply(&self, incoming: &Incoming) -> bool {
        incoming.conversation.is_direct() || incoming.mentions(self.handle())
    }

    /// The bot's answer, sent from the bot once this returns. `None` sends
    /// nothing. This runs in a queued job; an error fails the job, and the
    /// queue retries it.
    fn reply(
        &self,
        turn: BotTurn,
    ) -> impl Future<Output = laravel::Result<Option<OutgoingMessage>>> + Send;
}

/// The message a bot is deciding whether to answer.
#[derive(Clone, Debug)]
pub struct Incoming {
    /// The bot being asked.
    pub bot: ParticipantRef,
    /// The conversation the message was sent in.
    pub conversation: Conversation,
    /// The new message, with its body as plain text.
    pub message: Message,
}

impl Incoming {
    /// Whether the message mentions `@handle`, ignoring case. A mention must
    /// stand on its own: `@helper,` counts, `@helpers` does not.
    pub fn mentions(&self, handle: Option<&str>) -> bool {
        let Some(handle) = handle.filter(|handle| !handle.is_empty()) else {
            return false;
        };
        let wanted = format!("@{}", handle.to_lowercase());
        let body = self.message.body.to_lowercase();

        body.match_indices(&wanted).any(|(start, _)| {
            let before = body[..start].chars().next_back();
            let after = body[start + wanted.len()..].chars().next();
            let boundary = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));

            boundary(before) && boundary(after)
        })
    }
}

/// What a bot gets when it answers: the message, and the conversation's
/// recent history as the bot can see it.
#[derive(Clone, Debug)]
pub struct BotTurn {
    /// The bot that is answering.
    pub bot: ParticipantRef,
    /// The conversation to answer in.
    pub conversation: Conversation,
    /// The message to answer, with its body as plain text.
    pub message: Message,
    /// Messages before [`message`](Self::message), oldest first, up to
    /// [`Bot::history_limit`]. Unsent messages are left out.
    pub history: Vec<Message>,
    stream_id: String,
    streamed: Arc<AtomicBool>,
}

/// One line of a [`BotTurn::transcript`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TranscriptLine {
    /// Who sent the message.
    pub sender: ParticipantRef,
    /// Whether this bot sent it. For a chat model, these lines are the
    /// assistant's and the others are the user's.
    pub from_bot: bool,
    /// The message text.
    pub body: String,
}

impl BotTurn {
    /// A turn for `bot` answering `message`. The package builds these for
    /// [`Bot::reply`]; build one yourself to test a bot.
    pub fn new(
        bot: ParticipantRef,
        conversation: Conversation,
        message: Message,
        history: Vec<Message>,
    ) -> Self {
        Self {
            bot,
            conversation,
            message,
            history,
            stream_id: laravel::str::uuid().to_string(),
            streamed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Starts showing the reply live, as it is written. Members' pages get
    /// `BotReplyStarted` straight away, which works as a typing indicator;
    /// then [`ReplyStream::push`] sends the text as it comes. Return
    /// [`ReplyStream::finish`] from [`Bot::reply`] to save the full reply.
    pub async fn stream(&self) -> ReplyStream {
        let stream = ReplyStream {
            conversation_id: self.conversation.id,
            stream_id: self.stream_id.clone(),
            bot: self.bot.clone(),
            text: String::new(),
            pending: String::new(),
            seq: 0,
            last_flush: None,
            every: Duration::from_millis(100),
        };

        if !self.streamed.swap(true, Ordering::SeqCst) {
            crate::broadcasting::publish_now(
                self.conversation.id,
                "BotReplyStarted",
                serde_json::json!({
                    "conversation_id": self.conversation.id,
                    "stream_id": self.stream_id,
                    "bot": self.bot,
                    "reply_to": self.message.id,
                }),
            )
            .await;
        }

        stream
    }

    /// Tells pages that were shown a stream that it is over, with the saved
    /// reply, or `null` when the bot sent nothing or failed.
    async fn end_stream(&self, message: Option<&Message>) {
        if !self.streamed.load(Ordering::SeqCst) {
            return;
        }

        let ended = serde_json::json!({
            "conversation_id": self.conversation.id,
            "stream_id": self.stream_id,
            "bot": self.bot,
            "message": message,
        });
        match crate::events::message_payload(&ended) {
            Ok(payload) => {
                crate::broadcasting::publish_now(self.conversation.id, "BotReplyEnded", payload)
                    .await;
            }
            Err(error) => laravel::report(error),
        }
    }

    /// The history and then the message, oldest first, ready to map onto a
    /// chat model's list of messages.
    pub fn transcript(&self) -> Vec<TranscriptLine> {
        self.history
            .iter()
            .chain(std::iter::once(&self.message))
            .map(|message| TranscriptLine {
                sender: message.sender(),
                from_bot: message.sender() == self.bot,
                body: message.body.clone(),
            })
            .collect()
    }
}

/// A bot reply on its way to members' screens, from [`BotTurn::stream`].
///
/// Text is published straight to the conversation's channel, not through
/// the queue, as `BotReplyDelta` events of
/// `{ conversation_id, stream_id, bot, seq, delta }`. Pushes that come
/// faster than every 100 milliseconds are batched into one delta, so a model
/// that produces a token at a time doesn't send a request per token.
/// Clients append each `delta` to the bubble for `stream_id` in `seq` order.
///
/// A publish that fails is reported, not returned: the reply is still saved
/// when the bot returns it.
#[derive(Debug)]
pub struct ReplyStream {
    conversation_id: i64,
    stream_id: String,
    bot: ParticipantRef,
    text: String,
    pending: String,
    seq: u64,
    last_flush: Option<Instant>,
    every: Duration,
}

/// The most text one `BotReplyDelta` carries, to stay under the size of
/// request Reverb accepts. Text pushed in one long piece goes out in several.
const MAX_DELTA_CHARS: usize = 1_000;

impl ReplyStream {
    /// The id that ties the stream's events together.
    pub fn id(&self) -> &str {
        &self.stream_id
    }

    /// Everything pushed so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How often deltas go out at most. Defaults to every 100 milliseconds.
    pub fn every(mut self, interval: Duration) -> Self {
        self.every = interval;
        self
    }

    /// Adds text to the reply, and publishes what has built up when the
    /// last delta went out long enough ago.
    pub async fn push(&mut self, delta: impl AsRef<str>) {
        let delta = delta.as_ref();
        if delta.is_empty() {
            return;
        }

        self.text.push_str(delta);
        self.pending.push_str(delta);

        if self
            .last_flush
            .is_none_or(|last| last.elapsed() >= self.every)
        {
            self.flush().await;
        }
    }

    /// Publishes any text not sent yet.
    pub async fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }

        self.last_flush = Some(Instant::now());
        let pending: Vec<char> = std::mem::take(&mut self.pending).chars().collect();

        for delta in pending.chunks(MAX_DELTA_CHARS) {
            self.seq += 1;

            crate::broadcasting::publish_now(
                self.conversation_id,
                "BotReplyDelta",
                serde_json::json!({
                    "conversation_id": self.conversation_id,
                    "stream_id": self.stream_id,
                    "bot": self.bot,
                    "seq": self.seq,
                    "delta": delta.iter().collect::<String>(),
                }),
            )
            .await;
        }
    }

    /// Shows what the bot is doing, such as "Searching the docs…", as a
    /// `BotReplyStatus` event of `{ conversation_id, stream_id, bot, status }`.
    /// Pending text goes out first.
    pub async fn status(&mut self, status: impl Into<String>) {
        self.flush().await;

        crate::broadcasting::publish_now(
            self.conversation_id,
            "BotReplyStatus",
            serde_json::json!({
                "conversation_id": self.conversation_id,
                "stream_id": self.stream_id,
                "bot": self.bot,
                "status": status.into(),
            }),
        )
        .await;
    }

    /// Publishes the rest of the text and returns the whole reply as a text
    /// message, for [`Bot::reply`] to return. Nothing pushed means an empty
    /// message, which `send` refuses; return `None` instead.
    pub async fn finish(mut self) -> OutgoingMessage {
        self.flush().await;

        OutgoingMessage::text(std::mem::take(&mut self.text))
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// [`Bot`] with its future boxed, so different bots can share one list.
trait AnyBot: Send + Sync + 'static {
    fn participant(&self) -> ParticipantRef;
    fn history_limit(&self) -> u64;
    fn should_reply(&self, incoming: &Incoming) -> bool;
    fn reply(&self, turn: BotTurn) -> BoxFuture<'_, laravel::Result<Option<OutgoingMessage>>>;
}

impl<B: Bot> AnyBot for B {
    fn participant(&self) -> ParticipantRef {
        Bot::participant(self)
    }

    fn history_limit(&self) -> u64 {
        Bot::history_limit(self)
    }

    fn should_reply(&self, incoming: &Incoming) -> bool {
        Bot::should_reply(self, incoming)
    }

    fn reply(&self, turn: BotTurn) -> BoxFuture<'_, laravel::Result<Option<OutgoingMessage>>> {
        Box::pin(Bot::reply(self, turn))
    }
}

/// The application's bots. Add to it with
/// [`app.chat_bots()`](RegistersBots::chat_bots) in `with_services`.
#[derive(Default, Clone)]
pub struct Bots {
    bots: Vec<Arc<dyn AnyBot>>,
}

impl Bots {
    /// Registers a bot. A bot with the same participant replaces the earlier one.
    pub fn add(&mut self, bot: impl Bot) -> &mut Self {
        let who = Bot::participant(&bot);
        self.bots.retain(|existing| existing.participant() != who);
        self.bots.push(Arc::new(bot));
        self
    }

    /// Whether `who` is a registered bot.
    pub fn is_bot(&self, who: &impl Messageable) -> bool {
        self.find(&who.participant_ref()).is_some()
    }

    /// Whether no bots are registered.
    pub fn is_empty(&self) -> bool {
        self.bots.is_empty()
    }

    /// How many bots are registered.
    pub fn len(&self) -> usize {
        self.bots.len()
    }

    fn find(&self, who: &ParticipantRef) -> Option<&Arc<dyn AnyBot>> {
        self.bots.iter().find(|bot| &bot.participant() == who)
    }
}

/// Adds `app.chat_bots()` to the registrar.
pub trait RegistersBots {
    /// The bot registry, to [`add`](Bots::add) bots to.
    fn chat_bots(&mut self) -> &mut Bots;
}

impl RegistersBots for Registrar {
    fn chat_bots(&mut self) -> &mut Bots {
        self.builder::<Bots>()
    }
}

/// Queues a reply from each bot in the conversation that wants to answer.
/// A message from a bot never wakes a bot, so two bots can't talk in a loop.
pub(crate) async fn on_message_sent(
    event: Event<MessageSent>,
    bots: Inject<Bots>,
) -> laravel::Result<()> {
    if bots.is_empty() || bots.is_bot(&event.sender) {
        return Ok(());
    }

    // Ask only about the bots, however many members there are.
    let registered: Vec<ParticipantRef> = bots.bots.iter().map(|bot| bot.participant()).collect();
    let members = Participant::members_among(event.conversation_id, &registered).await?;
    let present: Vec<_> = bots
        .bots
        .iter()
        .filter(|bot| members.contains(&bot.participant()))
        .collect();

    if present.is_empty() {
        return Ok(());
    }

    let Some(conversation) = Conversation::find(event.conversation_id).await? else {
        return Ok(());
    };
    let Some(mut message) = Message::find(event.message_id).await? else {
        return Ok(());
    };
    // Bots read the plain text, such as to look for their @handle.
    message.decrypt()?;

    for bot in present {
        let incoming = Incoming {
            bot: bot.participant(),
            conversation: conversation.clone(),
            message: message.clone(),
        };

        if bot.should_reply(&incoming) {
            ReplyAsBot {
                conversation_id: conversation.id,
                message_id: message.id,
                bot: incoming.bot,
            }
            .dispatch()
            .await?;
        }
    }

    Ok(())
}

/// The queued job that asks one bot for its reply and sends it.
#[derive(Debug, Queueable)]
pub struct ReplyAsBot {
    /// The conversation to answer in.
    pub conversation_id: i64,
    /// The message to answer.
    pub message_id: i64,
    /// The bot that answers.
    pub bot: ParticipantRef,
}

#[job(name = "musonza_chat.reply_as_bot", tries = 3, backoff = [5.seconds(), 30.seconds()])]
impl ReplyAsBot {
    async fn handle(self, bots: Inject<Bots>) -> laravel::Result<()> {
        // The bot may have been unregistered, removed from the conversation,
        // or the conversation deleted while the job waited. Nothing to do then.
        let Some(bot) = bots.find(&self.bot).cloned() else {
            return Ok(());
        };
        let Some(mut conversation) = Conversation::find(self.conversation_id).await? else {
            return Ok(());
        };
        if !conversation.has_participant(&self.bot).await? {
            return Ok(());
        }
        // Hidden from the bot, if it was removed and added back meanwhile.
        let Some(message) = conversation
            .visible_message(&self.bot, self.message_id)
            .await?
        else {
            return Ok(());
        };
        // Unsent while the job waited: there is nothing left to answer.
        if message.is_unsent() {
            return Ok(());
        }

        let mut history = conversation
            .messages_for(
                &self.bot,
                MessagePage::before(message.id, bot.history_limit()),
            )
            .await?;
        history.retain(|message| !message.is_unsent());
        history.reverse();

        let turn = BotTurn::new(self.bot.clone(), conversation.clone(), message, history);

        match bot.reply(turn.clone()).await {
            Ok(Some(reply)) => {
                let sent = conversation
                    .send_answer(&self.bot, reply, Some(self.message_id))
                    .await;
                turn.end_stream(sent.as_ref().ok()).await;
                if let Err(error) = sent {
                    // Removed while it was answering, and maybe added back:
                    // as above, there is nothing left to answer.
                    if !conversation.has_participant(&self.bot).await?
                        || conversation
                            .visible_message(&self.bot, self.message_id)
                            .await?
                            .is_none()
                    {
                        return Ok(());
                    }
                    return Err(error);
                }
            }
            Ok(None) => turn.end_stream(None).await,
            Err(error) => {
                turn.end_stream(None).await;
                return Err(error);
            }
        }

        Ok(())
    }
}
