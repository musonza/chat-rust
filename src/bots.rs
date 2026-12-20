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

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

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
    pub bot: ParticipantRef,
    pub conversation: Conversation,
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
    pub bot: ParticipantRef,
    pub conversation: Conversation,
    pub message: Message,
    /// Messages before [`message`](Self::message), oldest first, up to
    /// [`Bot::history_limit`].
    pub history: Vec<Message>,
}

/// One line of a [`BotTurn::transcript`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TranscriptLine {
    pub sender: ParticipantRef,
    /// Whether this bot sent it. For a chat model, these lines are the
    /// assistant's and the others are the user's.
    pub from_bot: bool,
    pub body: String,
}

impl BotTurn {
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

    pub fn is_empty(&self) -> bool {
        self.bots.is_empty()
    }

    pub fn len(&self) -> usize {
        self.bots.len()
    }

    fn find(&self, who: &ParticipantRef) -> Option<&Arc<dyn AnyBot>> {
        self.bots.iter().find(|bot| &bot.participant() == who)
    }
}

/// Adds `app.chat_bots()` to the registrar.
pub trait RegistersBots {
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

    let members = Participant::query()
        .filter(Participant::conversation_id.eq(event.conversation_id))
        .get()
        .await?;
    let present: Vec<_> = members
        .iter()
        .filter_map(|member| bots.find(&member.who()))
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
    pub conversation_id: i64,
    pub message_id: i64,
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
        let Some(mut message) = Message::find(self.message_id).await? else {
            return Ok(());
        };
        message.decrypt()?;

        let mut history = conversation
            .messages_for(
                &self.bot,
                MessagePage::before(message.id, bot.history_limit()),
            )
            .await?;
        history.reverse();

        let turn = BotTurn {
            bot: self.bot.clone(),
            conversation: conversation.clone(),
            message,
            history,
        };

        if let Some(reply) = bot.reply(turn).await? {
            conversation.send(&self.bot, reply).await?;
        }

        Ok(())
    }
}
