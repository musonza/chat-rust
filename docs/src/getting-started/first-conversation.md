# Your first conversation

With the crate installed, everything is a method call away. These examples assume `alice`, `bob` and `carol` are users that implement `Messageable`, inside an async function that returns `laravel::Result`.

## Start a conversation

```rust
use musonza_chat::{Conversation, NewConversation};

// A direct conversation. There is only ever one per pair, so this returns
// the existing one when there is.
let mut dm = Conversation::find_or_start_direct(&alice, &bob).await?;

// A group. Whoever is `created_by` becomes its first admin.
let mut team = NewConversation::group([&alice, &bob, &carol])
    .name("Launch team")
    .created_by(&alice)
    .start()
    .await?;
```

## Send and read messages

```rust
use musonza_chat::MessagePage;

dm.send(&alice, "Hi Bob!").await?;
dm.send(&alice, "Are you free at 3?").await?;

// Newest first, as Bob can see them
let page = dm.messages_for(&bob, MessagePage::latest(25)).await?;
for message in &page {
    println!("{} {}: {}", message.id, message.sender_id, message.body);
}

dm.unread_count(&bob).await?;   // 2
dm.mark_read(&bob).await?;
dm.unread_count(&bob).await?;   // 0
```

Read state is a single position per participant (`last_read_message_id`), so marking a conversation read is one update however many messages it holds, and sending to a 500-person group writes one row.

## Build an inbox

```rust
use musonza_chat::{InboxOptions, inbox};

for entry in inbox(&bob, InboxOptions::default()).await? {
    println!(
        "{} ({} unread)",
        entry.conversation.name.as_deref().unwrap_or("Direct message"),
        entry.unread_count,
    );
}
```

The inbox lists Bob's conversations with pinned ones first, then by most recent activity, with unread and unread-mention counts, counted up to 100 in each.

## React, reply, edit

```rust
use musonza_chat::OutgoingMessage;

let question = team.send(&alice, "Lunch?").await?;
question.react(&bob, "👍").await?;
team.send(&carol, OutgoingMessage::text("Yes please").reply_to(question.id)).await?;

let mut typo = team.send(&bob, "Helo").await?;
typo.edit(&bob, "Hello").await?;
```

That's the core of it. The [guides](../guides/conversations.md) cover each feature in depth. To let a browser do all this, mount the JSON API next: [The JSON API and live updates](api-and-live-updates.md).
