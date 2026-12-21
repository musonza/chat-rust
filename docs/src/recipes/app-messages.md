# Posting messages from your own code

**Goal:** have your app take part in conversations: open a support conversation when an order is placed, post "Your order shipped" into it with a tracking link, and render that as a card rather than a plain bubble.

**Uses:** any `ParticipantRef` as a sender, `OutgoingMessage::kind` and `data`, and `NewConversation`.

## A participant for your app

Anything with a `kind` and an id can be a participant, with no table of its own. Use one for the voice of your app, or one per team:

```rust
use musonza_chat::ParticipantRef;

pub fn shop() -> ParticipantRef {
    ParticipantRef::new("shop", 1)
}
```

Teach your [participant details](../guides/participant-details.md) hook its name and avatar, so clients show "Acme Support" rather than `shop:1`.

## Start a conversation when something happens

Listen for your own event, and start a group with the customer and the shop, carrying the order id in `data`:

```rust
use laravel::event::Event;
use musonza_chat::NewConversation;
use serde_json::json;

async fn open_order_chat(event: Event<OrderPlaced>) -> laravel::Result<()> {
    let Some(customer) = User::find(event.user_id).await? else {
        return Ok(());
    };

    let mut chat = NewConversation::group([customer.participant_ref(), shop()])
        .name(format!("Order #{}", event.order_id))
        .created_by(&shop())       // the shop is admin; the customer can't rename it
        .data(json!({ "order_id": event.order_id }))
        .start()
        .await?;

    chat.send(&shop(), "Thanks for your order! Reply here with any questions.").await?;
    Ok(())
}
```

Keep the conversation id on the order (or look it up by `data` later), so other events can post into it.

## Post a structured message

`kind` is free text, and `data` is any JSON up to `CHAT_MAX_DATA_BYTES` (16 KiB by default). Clients switch on `kind` to render a card:

```rust
use musonza_chat::{Conversation, OutgoingMessage};

async fn order_shipped(event: Event<OrderShipped>) -> laravel::Result<()> {
    let Some(mut chat) = Conversation::find(event.conversation_id).await? else {
        return Ok(());
    };

    chat.send(
        &shop(),
        OutgoingMessage::text("Your order is on its way 🚚")   // the fallback text
            .kind("order_shipped")
            .data(json!({ "carrier": event.carrier, "tracking_url": event.tracking_url })),
    )
    .await?;
    Ok(())
}
```

```tsx
function MessageBody({ message }: { message: Message }) {
    switch (message.type) {
        case 'order_shipped':
            return (
                <a className="card" href={message.data.tracking_url}>
                    {message.body} · Track with {message.data.carrier}
                </a>
            );
        default:
            return <p>{message.body}</p>;
    }
}
```

Always give a readable `body` too: it's what unread emails, search and older clients show.

## Things to know

- The sender must be a member of the conversation, or `send` fails with `NotAParticipant`.
- The message is broadcast and counts as unread for everyone else, exactly like a person's. Customers get [unread emails](unread-email.md) for it if you've set those up.
- If the shop is also a registered bot, its messages never wake other bots.
- For one-way announcements that shouldn't be replied to, check `kind` in your client and hide the composer, or post into a group whose members you add yourself and whose `CHAT_MEMBER_REMOVAL` rules keep it tidy.
- Seeders work the same way; the demo's [`database/seeders/mod.rs`](https://github.com/musonza/chat-rust/blob/main/examples/demo/database/seeders/mod.rs) starts conversations and sends messages from code.
