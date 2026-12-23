# Mentions and pins

## Mentions

```rust
team.send(&alice, OutgoingMessage::text("@bob can you check?").mention(&bob)).await?;

let mentioned = team.unread_mention_count(&bob).await?;
let feed = musonza_chat::mentions_of(&bob, MessagePage::latest(25)).await?;
```

Mentions are stored as data, not parsed from the text: only the app knows its usernames, so it resolves `@bob` to a participant and passes it with `OutgoingMessage::mention` (or `mentions` on the send route, with ids or `{ kind, id }` values). Mentions of people outside the conversation, and of the sender, are dropped. Each mentioned member gets a `ParticipantsMentioned` broadcast on their own channel, an unread mention count in their inbox, and an entry in `mentions_of` (`GET /mentions`); mentions also get through a mute. Editing a message leaves its mentions as they were; unsending removes them.

## Pins

```rust
message.pin(&bob).await?;                           // for everyone
let pinned = team.pinned_messages(&carol, MessagePage::latest(25)).await?;   // most recently pinned first

team.pin_for(&bob).await?;                          // to the top of Bob's inbox only
```

Any member who can see a message can pin or unpin it, for everyone (`MessagePinned`, `MessageUnpinned`). Unsending a message unpins it. Pinning a conversation is personal: it moves that conversation to the top of the member's own inbox and nobody else's. Pinned conversations count towards the inbox `limit`.
