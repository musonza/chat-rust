# Unread messages by email

**Goal:** when someone has messages they haven't read for ten minutes, email them once, with a preview and a link back. Let them mute noisy groups, and let them opt into text messages too.

**Uses:** `chat_notify_unread`, the ready-made `UnreadMessages` notification, and Laravel for Rust notifications.

## 1. Say where users get email

```rust
// src/models/user.rs
use laravel::mail::Address;
use laravel::notification::ReceivesMail;

impl ReceivesMail for User {
    fn mail_address(&self) -> Option<Address> {
        Some(Address::new(&self.email).with_name(&self.name))
    }
}
```

## 2. Send `UnreadMessages`

`UnreadMessages` already builds the email (a subject such as "3 new messages in Trip" or "Ada mentioned you in Trip", up to five quoted messages, and the link), so you only pick its channels and register a notifier that finds the user:

```rust
// src/chat/notify.rs
use laravel::notification::{self, Mail, Notification};
use musonza_chat::UnreadMessages;

use crate::models::User;

impl Notification<User> for UnreadMessages {
    type Channels = Mail;
}

pub async fn notify(unread: UnreadMessages) -> laravel::Result<()> {
    if unread.recipient.kind != "user" {
        return Ok(());
    }
    if let Some(user) = User::find(unread.recipient.id.parse::<u64>()?).await? {
        notification::to(&user).send(unread).await?;
    }
    Ok(())
}
```

```rust
// src/app.rs
use musonza_chat::RegistersUnreadNotifier;

.with_services(|app| {
    app.chat_notify_unread(chat::notify);
})
```

## 3. Configure the delay and link

```shell
# .env
CHAT_NOTIFY_AFTER_MINUTES=10
CHAT_CONVERSATION_URL=https://example.com/chat/{conversation}
QUEUE_CONNECTION=database   # the delay needs a real queue
```

Run a queue worker. After each message, a delayed job checks who still hasn't read it and notifies them. One notification covers everything unread, so a burst of twenty messages is one email; the next comes only after newer messages arrive. Nobody hears about their own messages, and bots are never notified.

## 4. Mute buttons

A muted member is only notified about messages that mention them. The routes take care of it:

```ts
await api('PUT', `/conversations/${id}/mute`, { minutes: 60 * 8 }); // for 8 hours
await api('PUT', `/conversations/${id}/mute`);                      // until unmuted
await api('DELETE', `/conversations/${id}/mute`);
```

The inbox entry's `participant.muted_at` and `participant.muted_until` tell you which icon to show.

## Text messages for those who want them

Replace the `impl Notification` from step 2 with one that lists both channels and picks per user. `UnreadMessages` builds the text message too: the subject, the newest message cut to 100 characters, and the link.

```rust
use laravel::notification::{Mail, Notification, ReceivesSms, Selected, Sms};
use laravel::sms::PhoneNumber;

impl ReceivesSms for User {
    fn sms_number(&self) -> Option<PhoneNumber> {
        self.phone.as_deref().map(PhoneNumber::new)
    }
}

impl Notification<User> for UnreadMessages {
    type Channels = (Mail, Sms);

    fn channels(&self, user: &User, channels: &mut Selected<Self, User>) {
        channels.add(Mail);
        if user.sms_chat_alerts && self.mentioned {
            channels.add(Sms); // texts only when they're mentioned
        }
    }
}
```

## Your own wording

`UnreadMessages` can't take a second `ToMail`, so wrap it in a notification of your own and build the email from its fields (`conversation`, `unread_count`, `mentioned`, `messages` with plain-text bodies, sender `details`, `url`):

```rust
use laravel::mail::{Mailable, Message};
use laravel::notification::{Mail, Notification, ToMail};

pub struct ChatDigest(pub UnreadMessages);

impl Notification<User> for ChatDigest {
    type Channels = Mail;
}

impl ToMail<User> for ChatDigest {
    fn mail(&self, user: &User) -> laravel::Result<impl Mailable> {
        let unread = &self.0;
        let mut text = format!("Hi {},\n\n{}.\n", user.name, unread.subject());
        if let Some(url) = &unread.url {
            text.push_str(&format!("\nCatch up: {url}\n"));
        }
        Ok(Message::new().subject(unread.subject()).text(text))
    }
}

// in notify(): notification::to(&user).send(ChatDigest(unread)).await?;
```

## Notes

- Someone with the conversation open marks it read, so they aren't emailed. Make sure your client calls `POST /read` (see ["Seen by" read receipts](read-receipts.md#marking-read)).
- With `CHAT_ENCRYPT_MESSAGES` on, set `CHAT_NOTIFY_PREVIEWS=false` to keep message text out of inboxes.
- In tests, `laravel::notification::fake()` records what would have been sent. The demo files its "emails" in a mailbox page instead; see [`notify.rs`](https://github.com/musonza/chat-rust/blob/main/examples/demo/src/chat/notify.rs).
