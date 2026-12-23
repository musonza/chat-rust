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
//!         if let Some(user) = User::find(unread.recipient.id.parse::<i64>()?).await? {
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
//! registered bots and [anonymized](crate::participants::anonymize) people
//! are never notified, and members who
//! [muted](crate::Conversation::mute) the conversation are notified only
//! about messages that [mention](crate::OutgoingMessage::mention) them.
//!
//! Read state is the signal: someone with the conversation open marks it
//! read and gets nothing. The delay needs a real queue (`database`, Redis
//! or SQS); the `sync` queue ignores delays and notifies at once.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::container::{Inject, Registrar};
use laravel::db::{self, values};
use laravel::event::Event;
use laravel::mail::Mailable;
use laravel::notification::{Slack, ToChannel, ToMail, ToSms};
use laravel::queue::{Queueable, job};
use laravel::time::SignedDuration;

use crate::bots::Bots;
use crate::events::MessageSent;
use crate::models::{Conversation, Message, Participant};
use crate::participants::ANONYMIZED_KIND;
use crate::tables::{self, Sql, prefixed};
use crate::{ChatConfig, DetailsMap, MAX_UNREAD_COUNT, ParticipantRef, participant_details};

/// How many of the unread messages [`UnreadMessages::messages`] holds at most.
const PREVIEW_LIMIT: usize = 5;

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
    /// How many messages they haven't read, up to
    /// [`MAX_UNREAD_COUNT`].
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
            count if count >= MAX_UNREAD_COUNT => {
                format!("{}+ new messages in {place}", MAX_UNREAD_COUNT - 1)
            }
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

    laravel::queue::dispatch(NotifyUnread::new(event.conversation_id, event.message_id))
        .delay(delay)
        .await?;

    Ok(())
}

/// How many members one job notifies. A large group is split into several
/// jobs, since queue workers stop a job after 60 seconds by default.
const BATCH: usize = 100;

/// How many of a conversation's newest messages a job loads once and shares
/// between members, instead of asking for each member's unread messages.
const WINDOW: u64 = 200;

/// The queued job that, once a message has waited, notifies each member who
/// still hasn't read it. In a group with more than 100 people to notify, it
/// queues one job per 100 of them instead.
#[derive(Debug, Queueable)]
pub struct NotifyUnread {
    /// The conversation the message was sent in.
    pub conversation_id: i64,
    /// The message to check: members who have read past it are skipped.
    pub message_id: i64,
    /// Check only the memberships with these ids. Empty, the default, checks
    /// every member.
    #[serde(default)]
    pub membership_ids: Vec<i64>,
}

impl NotifyUnread {
    /// Checks every member of the conversation about `message_id`.
    pub fn new(conversation_id: i64, message_id: i64) -> Self {
        Self {
            conversation_id,
            message_id,
            membership_ids: Vec::new(),
        }
    }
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

        let mut due = due(&message);
        if !self.membership_ids.is_empty() {
            due = due.filter(Participant::id.is_in(self.membership_ids.clone()));
        }

        if self.membership_ids.is_empty() {
            let ids = due.pluck(Participant::id).await?;
            if ids.len() > BATCH {
                for chunk in ids.chunks(BATCH) {
                    laravel::queue::dispatch(NotifyUnread {
                        membership_ids: chunk.to_vec(),
                        ..NotifyUnread::new(self.conversation_id, self.message_id)
                    })
                    .await?;
                }
                return Ok(());
            }
        }

        let mut members = due.get().await?;
        members.retain(|member| {
            member.messageable_type != ANONYMIZED_KIND && !bots.is_bot(&member.who())
        });
        let batch = Batch::load(&conversation, &members).await?;
        let mut failure = None;

        for participant in &members {
            match notify_one(&*notifier, &conversation, participant, &batch, message.id).await {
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

/// The members to notify about `message`: those who haven't read it or been
/// notified about it, and haven't muted the conversation, unless something
/// they haven't seen mentions them.
fn due(message: &Message) -> db::Builder<Participant> {
    let id = message.id;
    let now = laravel::now().timestamp();
    let mentioned = tables::table(prefixed!("mentions as x")).filter(
        db::col("x.messageable_type").eq(db::col(prefixed!("participants.messageable_type")))
            & db::col("x.messageable_id").eq(db::col(prefixed!("participants.messageable_id")))
            & db::col("x.conversation_id").eq(db::col(prefixed!("participants.conversation_id")))
            & db::raw!(concat!(
                "x.message_id > coalesce(",
                prefixed!("participants.last_read_message_id"),
                ", 0)"
            ))
            & db::raw!(concat!(
                "x.message_id > coalesce(",
                prefixed!("participants.cleared_through_message_id"),
                ", 0)"
            ))
            & db::raw!(concat!(
                "x.message_id > coalesce(",
                prefixed!("participants.notified_through_message_id"),
                ", 0)"
            )),
    );

    Participant::query()
        .filter(
            Participant::conversation_id.eq(message.conversation_id)
                & !Participant::of(&message.sender())
                & (Participant::last_read_message_id.is_null()
                    | Participant::last_read_message_id.lt(id))
                & (Participant::cleared_through_message_id.is_null()
                    | Participant::cleared_through_message_id.lt(id))
                & (Participant::notified_through_message_id.is_null()
                    | Participant::notified_through_message_id.lt(id))
                & (Participant::muted_at.is_null()
                    | Participant::muted_until.le(now)
                    | db::exists(mentioned)),
        )
        .order_by(Participant::id)
}

#[derive(Debug, db::FromRow)]
struct SentRow {
    id: i64,
    sender_type: String,
    sender_id: String,
}

#[derive(Debug, db::FromRow)]
struct DeletedRow {
    message_id: i64,
    messageable_type: String,
    messageable_id: String,
}

#[derive(Debug, db::FromRow)]
struct MentionedRow {
    messageable_type: String,
    messageable_id: String,
    latest: i64,
}

/// What the members of one batch need, loaded once for all of them.
struct Batch {
    /// Each member's unread messages by membership id, newest first, up to
    /// [`MAX_UNREAD_COUNT`].
    unread: HashMap<i64, Vec<i64>>,
    /// The newest message that mentions each member, if any does.
    mentioned: HashMap<ParticipantRef, i64>,
    /// The messages to quote, with plain text bodies.
    previews: HashMap<i64, Message>,
    /// Who sent those messages.
    details: DetailsMap,
}

impl Batch {
    async fn load(conversation: &Conversation, members: &[Participant]) -> laravel::Result<Self> {
        let mut batch = Batch {
            unread: HashMap::new(),
            mentioned: HashMap::new(),
            previews: HashMap::new(),
            details: DetailsMap::new(),
        };
        if members.is_empty() {
            return Ok(batch);
        }

        // A bound limit, for the reason given in `Conversation::messages_as`.
        let window = WINDOW as i64;
        let recent = Sql::new(
            "SELECT id, sender_type, sender_id FROM chat_messages
             WHERE conversation_id = {conversation} AND unsent_at IS NULL
             ORDER BY id DESC
             LIMIT {window}",
        )
        .bind("conversation", conversation.id)
        .bind("window", window)
        .query()?
        .select_as::<SentRow>()
        .await?;
        let recent: Vec<(i64, ParticipantRef)> = recent
            .into_iter()
            .map(|row| (row.id, ParticipantRef::new(row.sender_type, row.sender_id)))
            .collect();
        // The window holds every message after this one.
        let complete_after = match recent.last() {
            Some((oldest, _)) if recent.len() as u64 == WINDOW => *oldest,
            _ => 0,
        };

        let people: Vec<ParticipantRef> = members.iter().map(Participant::who).collect();
        let deleted: Vec<DeletedRow> = tables::table(prefixed!("message_deletions"))
            .select(["message_id", "messageable_type", "messageable_id"])
            .filter(
                db::col("message_id").is_in(recent.iter().map(|(id, _)| *id).collect::<Vec<_>>())
                    & Participant::of_any(&people),
            )
            .get()
            .await?;
        let deleted: HashSet<(ParticipantRef, i64)> = deleted
            .into_iter()
            .map(|row| {
                let who = ParticipantRef::new(row.messageable_type, row.messageable_id);
                (who, row.message_id)
            })
            .collect();

        for (member, who) in members.iter().zip(&people) {
            let after = member.seen_through();
            let mut unread: Vec<i64> = recent
                .iter()
                .take_while(|(id, _)| *id > after)
                .filter(|(id, sender)| sender != who && !deleted.contains(&(who.clone(), *id)))
                .map(|(id, _)| *id)
                .take(MAX_UNREAD_COUNT as usize)
                .collect();
            if (unread.len() as u64) < MAX_UNREAD_COUNT && after < complete_after {
                // They wrote or deleted most of the window themselves.
                unread = conversation.unread_ids(member).await?;
            }
            batch.unread.insert(member.id, unread);
        }

        let mentioned: Vec<MentionedRow> = tables::table(prefixed!("mentions"))
            .select((
                "messageable_type",
                "messageable_id",
                db::raw!("max(message_id)").alias("latest"),
            ))
            .filter(db::col("conversation_id").eq(conversation.id) & Participant::of_any(&people))
            .group_by(["messageable_type", "messageable_id"])
            .get()
            .await?;
        batch.mentioned = mentioned
            .into_iter()
            .map(|row| {
                let who = ParticipantRef::new(row.messageable_type, row.messageable_id);
                (who, row.latest)
            })
            .collect();

        let quoted: BTreeSet<i64> = batch
            .unread
            .values()
            .flat_map(|ids| ids.iter().take(PREVIEW_LIMIT))
            .copied()
            .collect();
        let mut previews = Message::query()
            .filter(Message::id.is_in(quoted.into_iter().collect::<Vec<_>>()))
            .get()
            .await?;
        Message::decrypt_all(&mut previews)?;
        if !laravel::config().section::<ChatConfig>().notify_previews {
            for message in &mut previews {
                message.body.clear();
                message.data = None;
            }
        }
        batch.details = participant_details(previews.iter().map(Message::sender)).await?;
        batch.previews = previews.into_iter().map(|m| (m.id, m)).collect();

        Ok(batch)
    }
}

/// Notifies one member about what they haven't read, if any of it is new
/// since their last notification.
async fn notify_one(
    notifier: &dyn AnyNotifier,
    conversation: &Conversation,
    participant: &Participant,
    batch: &Batch,
    trigger: i64,
) -> laravel::Result<()> {
    let notified_through = participant.notified_through_message_id.unwrap_or(0);
    let unread = batch
        .unread
        .get(&participant.id)
        .map_or(&[][..], Vec::as_slice);
    let Some(newest) = unread.first().copied() else {
        return Ok(());
    };
    if newest <= notified_through {
        return Ok(());
    }

    let me = participant.who();
    let since = participant.seen_through().max(notified_through);
    let mentioned = batch.mentioned.get(&me).is_some_and(|id| *id > since);
    if participant.is_muted() && !mentioned {
        return Ok(());
    }

    // Claim the notification, so two jobs that run at once don't both send
    // it, and skip whoever read the message since the batch was loaded.
    let claimed = Participant::query()
        .filter(
            Participant::id.eq(participant.id)
                & (Participant::last_read_message_id.is_null()
                    | Participant::last_read_message_id.lt(trigger))
                & (Participant::notified_through_message_id.is_null()
                    | Participant::notified_through_message_id.lt(trigger)),
        )
        .update_values(values! { notified_through_message_id: newest })
        .await?;
    if claimed == 0 {
        return Ok(());
    }

    let mut messages: Vec<Message> = unread
        .iter()
        .take(PREVIEW_LIMIT)
        .filter_map(|id| batch.previews.get(id).cloned())
        .collect();
    messages.reverse();
    let senders: HashSet<ParticipantRef> = messages.iter().map(Message::sender).collect();
    let details = batch
        .details
        .iter()
        .filter(|(who, _)| senders.contains(who))
        .map(|(who, details)| (who.clone(), details.clone()))
        .collect();
    let config = laravel::config().section::<ChatConfig>().clone();
    let url = Some(config.conversation_url.trim())
        .filter(|url| !url.is_empty())
        .map(|url| url.replace("{conversation}", &conversation.id.to_string()));

    let sent = notifier
        .notify(UnreadMessages {
            recipient: me,
            conversation: conversation.clone(),
            unread_count: unread.len() as u64,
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
