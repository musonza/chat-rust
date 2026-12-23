# Unread notifications

Tell people about messages they haven't read, by email, SMS or Slack, after the messages sit unread for a while. The package knows participants only as a `ParticipantRef`, so you register a notifier that finds the user and sends `UnreadMessages`, a ready-made Laravel for Rust notification that already builds the email, the text message and the Slack message:

```rust
use laravel::notification::{self, Mail, Notification};
use musonza_chat::{RegistersUnreadNotifier, UnreadMessages};

impl Notification<User> for UnreadMessages {
    type Channels = Mail; // or (Mail, Sms, Slack), with channels() to follow each user's settings
}

// src/app.rs
.with_services(|app| {
    app.chat_notify_unread(|unread: UnreadMessages| async move {
        if let Some(user) = User::find(unread.recipient.id.parse::<i64>()?).await? {
            notification::to(&user).send(unread).await?;
        }
        Ok(())
    });
})
```

After each message a queued job waits `CHAT_NOTIFY_AFTER_MINUTES` (default 10) and then notifies every member who still hasn't read it. One notification covers everything they haven't read, so a burst of messages leads to one email, and the next comes only when newer messages arrive. Nobody hears about their own messages, registered bots are never notified, and members who muted the conversation (`conversation.mute(&who, until)`, or `PUT /conversations/{id}/mute` with optional `minutes`) only hear about messages that mention them.

`UnreadMessages` carries the recipient, the conversation, `unread_count`, `mentioned`, up to five of the newest unread messages with plain-text bodies, the senders' [details](participant-details.md) and a link, so you can build your own wording or templates instead. Its `subject()` reads like "3 new messages in Trip" or "Ada mentioned you in Trip". `unread_count` stops at 100, and the subject then says "99+ new messages".

To send push notifications to phones, register a notifier that calls your push service; [Use it from a mobile app](../getting-started/mobile-apps.md#4-send-push-notifications) has one for Firebase.

When more than 100 people in a group need telling, the job queues one job per 100 of them, so a large group doesn't hit the queue worker's timeout.

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_NOTIFY_AFTER_MINUTES` | `10` | How long a message sits unread before its recipients are notified |
| `CHAT_NOTIFY_PREVIEWS` | `true` | Quote messages in notifications. Turn it off to keep message text out of email, SMS and Slack, for example with `CHAT_ENCRYPT_MESSAGES` on |
| `CHAT_CONVERSATION_URL` | empty | A link to put in notifications, with `{conversation}` for the id, such as `https://example.com/chat/{conversation}` |

Read state is the signal: someone with the conversation open marks it read and isn't notified. The delay needs a real queue connection (`database`, Redis or SQS); the `sync` queue runs jobs at once and ignores delays.

For a complete example with an email template, see the [unread messages by email](../recipes/unread-email.md) recipe.
