//! Unread notifications: tell people about messages they haven't read,
//! by email, SMS or Slack, after the messages sit unread for a while.
//!
//! The package knows participants only as a [`ParticipantRef`], so the
//! application says how to reach someone. Register an [`UnreadNotifier`]
//! that loads the recipient and sends [`UnreadMessages`] through
//! `laravel::notification`:
//!
//! ```ignore
//! use laravel::notification::{self, Mail, Notification};
//! use musonza_chat::{RegistersUnreadNotifier, UnreadMessages};
//!
//! // UnreadMessages already builds the email, the text message and the
//! // Slack message. Pick the channels your users receive.
//! impl Notification<User> for UnreadMessages {
//!     type Channels = Mail;
//! }
//!
//! // src/app.rs
//! .with_services(|app| {
//!     app.chat_notify_unread(|unread: UnreadMessages| async move {
//!         if let Some(user) = User::find(unread.recipient.id).await? {
//!             notification::to(&user).send(unread).await?;
//!         }
//!         Ok(())
//!     });
//! })
//! ```
//!
//! After each message, a queued job waits `CHAT_NOTIFY_AFTER_MINUTES`
//! (10 by default) and then notifies each member who still hasn't read it.
//! One notification covers everything unread, so a burst of messages leads
//! to one notification, not one per message; the next comes only after
//! newer messages arrive. Nobody is notified about their own messages,
//! registered bots are never notified, and members who
//! [muted](crate::Conversation::mute) the conversation are notified only
//! about messages that [mention](crate::OutgoingMessage::mention) them.
//!
//! Read state is the signal: someone with the conversation open marks it
//! read and gets nothing. The delay needs a real queue (`database`, Redis
//! or SQS); the `sync` queue ignores delays and notifies at once.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::container::{Inject, Registrar};
use laravel::db::values;
use laravel::event::Event;
use laravel::mail::Mailable;
use laravel::notification::{Slack, ToChannel, ToMail, ToSms};
use laravel::queue::{Queueable, job};
use laravel::time::SignedDuration;

use crate::bots::Bots;
use crate::events::MessageSent;
use crate::models::{Conversation, Mention, Message, Participant};
use crate::{ChatConfig, DetailsMap, ParticipantRef, participant_details};

/// How many of the unread messages [`UnreadMessages::messages`] holds at most.
const PREVIEW_LIMIT: u64 = 5;

/// What one person hasn't read in one conversation, handed to the
/// application's [`UnreadNotifier`].
///
/// It is also a ready-made notification: it implements `ToMail`, `ToSms`
/// and `ToChannel<Slack>` for any notifiable, so the application only adds
/// `impl Notification<User> for UnreadMessages` with the channels it wants.
/// Build your own messages from the fields instead when you want other
/// wording or a template.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct UnreadMessages {
    /// Who to notify.
    pub recipient: ParticipantRef,
    /// The conversation the unread messages are in.
    pub conversation: Conversation,
    /// How many messages they haven't read.
    pub unread_count: u64,
    /// Whether any message new since their last notification mentions them.
    pub mentioned: bool,
    /// The newest unread messages, up to five, oldest first, with plain
    /// text bodies. Bodies are empty when `CHAT_NOTIFY_PREVIEWS` is off.
    pub messages: Vec<Message>,
    /// What the [`ParticipantDetails`](crate::ParticipantDetails) hook says
    /// about the senders of [`messages`](Self::messages).
    pub details: DetailsMap,
    /// A link to the conversation, from `CHAT_CONVERSATION_URL`.
    pub url: Option<String>,
}

impl UnreadMessages {
    /// A sender's name: the `name` the details hook gave, or "Someone".
    pub fn sender_name(&self, sender: &ParticipantRef) -> String {
        self.details
            .get(sender)
            .and_then(|details| details.get("name"))
            .and_then(|name| name.as_str())
            .filter(|name| !name.trim().is_empty())
            .map_or_else(|| "Someone".to_owned(), str::to_owned)
    }

    /// The conversation's name, or the names of who wrote in a conversation
    /// without one.
    fn place(&self) -> String {
        if let Some(name) = self
            .conversation
            .name
            .as_deref()
            .filter(|n| !n.trim().is_empty())
        {
            return name.to_owned();
        }

        let mut senders: Vec<String> = Vec::new();
        for message in &self.messages {
            let name = self.sender_name(&message.sender());
            if !senders.contains(&name) {
                senders.push(name);
            }
        }

        match senders.as_slice() {
            [] => "a conversation".to_owned(),
            [one] => format!("your conversation with {one}"),
            _ => format!("your conversation with {}", senders.join(", ")),
        }
    }

    /// A one-line summary, such as "3 new messages in Design team" or
    /// "Ada mentioned you in Design team".
    pub fn subject(&self) -> String {
        let place = self.place();

        if self.mentioned {
            let who = self
                .messages
                .last()
                .map_or_else(|| "Someone".to_owned(), |m| self.sender_name(&m.sender()));
            return format!("{who} mentioned you in {place}");
        }

        match self.unread_count {
            1 => format!("1 new message in {place}"),
            count => format!("{count} new messages in {place}"),
        }
    }

    /// The previews, one "Name: text" line per message. Empty when
    /// `CHAT_NOTIFY_PREVIEWS` is off.
    pub fn preview_lines(&self) -> Vec<String> {
        self.messages
            .iter()
            .filter(|message| !message.body.is_empty())
            .map(|message| format!("{}: {}", self.sender_name(&message.sender()), message.body))
            .collect()
    }

    /// The plain text of the email: the summary, the previews and the link.
    pub fn text(&self) -> String {
        let mut text = format!("{}.\n", self.subject());

        let lines = self.preview_lines();
        if !lines.is_empty() {
            text.push('\n');
            for line in lines {
                text.push_str(&line);
                text.push('\n');
            }
        }

        if let Some(url) = &self.url {
            text.push_str(&format!("\nOpen the conversation: {url}\n"));
        }

        text
    }
}

impl<N> ToMail<N> for UnreadMessages {
    fn mail(&self, _notifiable: &N) -> laravel::Result<impl Mailable> {
        Ok(laravel::mail::Message::new()
            .subject(self.subject())
            .text(self.text()))
    }
}

impl<N> ToSms<N> for UnreadMessages {
    /// The summary, the newest preview cut to 100 characters, and the link.
    fn sms(&self, _notifiable: &N) -> laravel::Result<impl Into<laravel::sms::Message>> {
        let mut text = self.subject();

        if let Some(line) = self.preview_lines().last() {
            let mut preview: String = line.chars().take(100).collect();
            if preview.len() < line.len() {
                preview.push('…');
            }
            text.push_str(&format!(": {preview}"));
        }

        if let Some(url) = &self.url {
            text.push_str(&format!(" {url}"));
        }

        Ok(text)
    }
}

impl<N> ToChannel<Slack, N> for UnreadMessages {
    fn message(&self, _notifiable: &N) -> laravel::Result<impl Into<laravel::slack::Message>> {
        let mut text = self.subject();
        for line in self.preview_lines() {
            text.push_str(&format!("\n> {line}"));
        }

        Ok(match &self.url {
            Some(url) => laravel::slack::Message::new(laravel::slack::markdown!(
                "{}\n{}",
                text,
                laravel::slack::link(url, "Open the conversation")
            )),
            None => laravel::slack::Message::new(text),
        })
    }
}

/// Sends unread notifications for the application; see the
/// [module docs](self). Any `Fn(UnreadMessages) -> impl Future` closure is one.
pub trait UnreadNotifier: Send + Sync + 'static {
    /// Tell `unread.recipient` about their unread messages. This runs in a
    /// queued job; an error fails the job, and the queue retries it for
    /// whoever wasn't notified yet.
    fn notify(&self, unread: UnreadMessages) -> impl Future<Output = laravel::Result<()>> + Send;
}

impl<F, Fut> UnreadNotifier for F
where
    F: Fn(UnreadMessages) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<()>> + Send,
{
    fn notify(&self, unread: UnreadMessages) -> impl Future<Output = laravel::Result<()>> + Send {
        self(unread)
    }
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

trait AnyNotifier: Send + Sync + 'static {
    fn notify(&self, unread: UnreadMessages) -> BoxFuture<'_, laravel::Result<()>>;
}

impl<T: UnreadNotifier> AnyNotifier for T {
    fn notify(&self, unread: UnreadMessages) -> BoxFuture<'_, laravel::Result<()>> {
        Box::pin(UnreadNotifier::notify(self, unread))
    }
}

/// The application's [`UnreadNotifier`], if it registered one with
/// [`app.chat_notify_unread(..)`](RegistersUnreadNotifier::chat_notify_unread).
#[derive(Default, Clone)]
pub struct UnreadNotifications {
    notifier: Option<Arc<dyn AnyNotifier>>,
}

impl UnreadNotifications {
    /// Sets the notifier, replacing any earlier one.
    pub fn set(&mut self, notifier: impl UnreadNotifier) -> &mut Self {
        self.notifier = Some(Arc::new(notifier));
        self
    }

    /// Whether unread notifications are on.
    pub fn is_enabled(&self) -> bool {
        self.notifier.is_some()
    }
}

/// Adds `app.chat_notify_unread(..)` to the registrar.
pub trait RegistersUnreadNotifier {
    /// Turns unread notifications on, sent by `notifier`.
    fn chat_notify_unread(&mut self, notifier: impl UnreadNotifier) -> &mut UnreadNotifications;
}

impl RegistersUnreadNotifier for Registrar {
    fn chat_notify_unread(&mut self, notifier: impl UnreadNotifier) -> &mut UnreadNotifications {
        self.builder::<UnreadNotifications>().set(notifier)
    }
}

/// Queues the unread check for a message just sent, when the application
/// has a notifier.
pub(crate) async fn on_message_sent(
    event: Event<MessageSent>,
    notifications: Inject<UnreadNotifications>,
) -> laravel::Result<()> {
    if !notifications.is_enabled() {
        return Ok(());
    }

    let minutes = laravel::config()
        .section::<ChatConfig>()
        .notify_after_minutes;
    let delay = SignedDuration::from_mins(i64::try_from(minutes).unwrap_or(i64::MAX / 60));

    laravel::queue::dispatch(NotifyUnread {
        conversation_id: event.conversation_id,
        message_id: event.message_id,
    })
    .delay(delay)
    .await?;

    Ok(())
}

/// The queued job that, once a message has waited, notifies each member who
/// still hasn't read it.
#[derive(Debug, Queueable)]
pub struct NotifyUnread {
    /// The conversation the message was sent in.
    pub conversation_id: i64,
    /// The message to check: members who have read past it are skipped.
    pub message_id: i64,
}

#[job(name = "musonza_chat.notify_unread", tries = 3, backoff = [30.seconds(), 2.minutes()])]
impl NotifyUnread {
    async fn handle(
        self,
        notifications: Inject<UnreadNotifications>,
        bots: Inject<Bots>,
    ) -> laravel::Result<()> {
        let Some(notifier) = notifications.notifier.clone() else {
            return Ok(());
        };
        let Some(conversation) = Conversation::find(self.conversation_id).await? else {
            return Ok(());
        };
        let Some(message) = Message::find(self.message_id).await? else {
            return Ok(());
        };
        if message.is_unsent() {
            return Ok(());
        }

        let mut failure = None;

        for participant in conversation.participants().await? {
            let who = participant.who();
            if who == message.sender() || bots.is_bot(&who) {
                continue;
            }

            match notify_one(&*notifier, &conversation, &participant, message.id).await {
                Ok(()) => {}
                // Keep the first error to fail the job with; report the rest.
                Err(error) if failure.is_none() => failure = Some(error),
                Err(error) => laravel::report(error),
            }
        }

        // Retry for whoever failed; the others are marked as notified and
        // are skipped next time.
        failure.map_or(Ok(()), Err)
    }
}

/// Notifies one member about what they haven't read, if `trigger` is still
/// unread and new since their last notification.
async fn notify_one(
    notifier: &dyn AnyNotifier,
    conversation: &Conversation,
    participant: &Participant,
    trigger: i64,
) -> laravel::Result<()> {
    let read_through = participant
        .last_read_message_id
        .unwrap_or(0)
        .max(participant.cleared_through_message_id.unwrap_or(0));
    let notified_through = participant.notified_through_message_id.unwrap_or(0);

    if read_through >= trigger || notified_through >= trigger {
        return Ok(());
    }

    let me = participant.who();
    let unread = Message::conversation_id.eq(conversation.id)
        & Message::id.gt(read_through)
        & Message::unsent_at.is_null()
        & !(Message::sender_type.eq(me.kind.as_str()) & Message::sender_id.eq(me.id.as_str()))
        & Message::id.is_not_in(Message::deleted_ids_for(&me));

    let mut messages = Message::query()
        .filter(unread.clone())
        .order_by(Message::id.desc())
        .limit(PREVIEW_LIMIT)
        .get()
        .await?;

    let Some(newest) = messages.first().map(|m| m.id) else {
        return Ok(());
    };
    if newest <= notified_through {
        return Ok(());
    }

    let since = read_through.max(notified_through);
    let mentioned = Mention::query()
        .filter(
            Mention::of(&me)
                & Mention::conversation_id.eq(conversation.id)
                & Mention::message_id.gt(since),
        )
        .exists()
        .await?;

    if participant.is_muted() && !mentioned {
        return Ok(());
    }

    // Claim the notification, so two jobs that run at once don't both send it.
    let claimed = Participant::query()
        .filter(
            Participant::id.eq(participant.id)
                & (Participant::notified_through_message_id.is_null()
                    | Participant::notified_through_message_id.lt(trigger)),
        )
        .update_values(values! { notified_through_message_id: newest })
        .await?;
    if claimed == 0 {
        return Ok(());
    }

    let unread_count = Message::query().filter(unread).count().await? as u64;

    let config = laravel::config().section::<ChatConfig>().clone();
    Message::decrypt_all(&mut messages)?;
    messages.reverse();
    if !config.notify_previews {
        for message in &mut messages {
            message.body.clear();
            message.data = None;
        }
    }

    let details = participant_details(messages.iter().map(Message::sender)).await?;
    let url = Some(config.conversation_url.trim())
        .filter(|url| !url.is_empty())
        .map(|url| url.replace("{conversation}", &conversation.id.to_string()));

    let sent = notifier
        .notify(UnreadMessages {
            recipient: me,
            conversation: conversation.clone(),
            unread_count,
            mentioned,
            messages,
            details,
            url,
        })
        .await;

    if sent.is_err() {
        // Give the claim back, so the retry notifies them.
        Participant::query()
            .filter(Participant::id.eq(participant.id))
            .update_values(values! {
                notified_through_message_id: participant.notified_through_message_id
            })
            .await?;
    }

    sent
}
