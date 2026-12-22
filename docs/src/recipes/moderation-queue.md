# A moderation queue

**Goal:** let members report messages, alert your moderators when something is reported, and give moderators a page of the most-reported messages with a way to act on them.

**Uses:** `message.flag`, the `MessageFlagged` event, `Message::most_flagged`, `message.flags()` and `message.remove()`.

The package stores reports but has no moderator route, because who may moderate is up to your app.

## Reporting

Members report with the routes, and take a report back the same way:

```ts
await api('POST', `/conversations/${id}/messages/${messageId}/flag`, { reason: 'spam' });
await api('DELETE', `/conversations/${id}/messages/${messageId}/flag`);
```

Each message in `GET /conversations/{id}/messages` has `flagged: true` when the logged-in user reported it, so the menu can say "Withdraw report". One report per person per message, reasons up to 500 characters, and nobody can report their own messages.

## Alerting moderators

`MessageFlagged` is dispatched after each report but never broadcast, so reporters stay anonymous to the conversation. Listen for it:

```rust
use laravel::event::Event;
use musonza_chat::events::MessageFlagged;
use musonza_chat::Message;

async fn alert_moderators(event: Event<MessageFlagged>) -> laravel::Result<()> {
    let Some(message) = Message::find(event.message_id).await? else {
        return Ok(());
    };
    let reports = message.flags().await?.len();

    // Only bother a human from the second report on.
    if reports >= 2 {
        // Post to your moderators' Slack channel, email them, open a ticket...
    }
    Ok(())
}

// src/app.rs
.with_services(|app| {
    app.events().listen(alert_moderators);
})
```

Copy the text now if moderators need it later: if the sender unsends the message, or a moderator removes it, its text is gone, though the reports stay.

## The queue page

```rust
// src/http/handlers/moderation.rs
use laravel::auth::Authenticated;
use laravel::prelude::*;
use musonza_chat::{FlaggedMessage, FlaggedPage, Message};
use serde_json::{Value, json};

use crate::models::User;

/// `GET /moderation`: messages reported by at least two people, most reported first.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Vec<Value>>> {
    ensure_moderator(&user)?;

    let queue: Vec<FlaggedMessage> = Message::most_flagged(2, FlaggedPage::first(50)).await?;
    let mut rows = Vec::with_capacity(queue.len());
    for flagged in queue {
        let reasons: Vec<Option<String>> =
            flagged.message.flags().await?.into_iter().map(|flag| flag.reason).collect();
        rows.push(json!({
            "message": flagged.message,      // body is plain text, even with encryption on
            "reports": flagged.flag_count,
            "reasons": reasons,
        }));
    }
    Ok(Json(rows))
}

fn ensure_moderator(user: &User) -> laravel::Result<()> {
    if user.is_moderator {
        Ok(())
    } else {
        Err(laravel::abort_with(403, "Moderators only."))
    }
}
```

For the next page, pass `FlaggedPage::before(cursor, 50)`, where `cursor` is the last message's `flagged.cursor()`. A cursor turns into text and back (`to_string`, `parse`), so it can travel in a query string.

Mount it behind your login, outside the package's routes: `route.get("/moderation", moderation::index);`.

## Acting on a report

What a moderator can do depends on what your app allows. Some building blocks:

- **Remove the message:** `message.remove()` empties it for everyone and deletes its files, whoever sent it and however old it is. It sets `removed_at`, so clients can show "removed by a moderator", takes the message out of `most_flagged`, and broadcasts `MessageRemoved` without naming the moderator.
- **Remove the sender from the group:** `conversation.remove_participants(&[message.sender()])`, the unchecked call for trusted code.
- **Hide it for one person:** `message.delete_for(&reporter)` takes it out of their timeline only.
- **Dismiss the reports:** delete them with `MessageFlag::query().filter(MessageFlag::message_id.eq(id)).delete().await?`.

A route for the first of these:

```rust
/// `POST /moderation/{message}/remove`
pub async fn remove(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<i64>,
) -> laravel::Result<Json<Value>> {
    ensure_moderator(&user)?;
    let Some(mut message) = Message::find(id).await? else {
        return Err(laravel::abort_with(404, "No such message."));
    };
    let removed = message.remove().await?;
    // Record who did it here: the package doesn't keep an audit trail.
    Ok(Json(json!({ "removed": removed })))
}
```

In the browser, treat `MessageRemoved` like `MessageUnsent`, and check `removed_at` on loaded messages:

```tsx
{message.removed_at ? <em>Removed by a moderator</em> : message.unsent_at ? <em>Message unsent</em> : <p>{message.body}</p>}
```

Record what each moderator did in a table of your own; the package doesn't keep an audit trail.
