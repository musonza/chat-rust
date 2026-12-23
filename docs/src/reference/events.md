# Events and channels

Every change dispatches an event after its transaction commits. They are ordinary Laravel for Rust events in `musonza_chat::events`, so your app can listen to any of them (to alert moderators or update counters), and most are also broadcast to browsers.

## Listening in Rust

```rust
use laravel::event::Event;
use musonza_chat::events::MessageFlagged;

async fn alert_moderators(event: Event<MessageFlagged>) -> laravel::Result<()> {
    // event.conversation_id, event.message_id, event.by, event.reason
    Ok(())
}

// src/app.rs
.with_services(|app| {
    app.events().listen(alert_moderators);
})
```

## Every event

Every payload carries `conversation_id`. Participants are `{ kind, id }` objects.

| Event | Payload | Broadcast on |
| --- | --- | --- |
| `ConversationStarted` | `conversation_id` | Not broadcast. New members hear `ParticipantsJoined` on their own channel |
| `ParticipantsJoined` | `participants`, `channel_version` (for the channels from now on; see [When members change](../guides/live-updates.md#when-members-change)) | The conversation, on the channel it had before, and each added participant's own channel |
| `ParticipantsLeft` | `participants` (empty when a member was [anonymized](../guides/participant-details.md)), `channel_version` (as above) | The conversation, on the channel it had before, and each removed participant's own channel |
| `ConversationUpdated` | `name`, `data` | The conversation |
| `ParticipantRoleChanged` | `participant`, `role` | The conversation |
| `MessageSent` | `message_id`, `sender`, `message`, `attachments` | The conversation |
| `MessageEdited` | `message_id` (not the text, which some members may not see; listeners in Rust also get `message`) | The conversation |
| `MessageUnsent` | `message_id`, `by` | The conversation |
| `MessageRemoved` | `message_id` (a moderator removed it; who isn't said) | The conversation |
| `MessagesRead` | `by`, `last_read_message_id` | The conversation |
| `MessageReactionAdded` | `message_id`, `reaction`, `by` | The conversation |
| `MessageReactionRemoved` | `message_id`, `reaction`, `by` | The conversation |
| `MessagePinned` | `message_id`, `by` | The conversation |
| `MessageUnpinned` | `message_id`, `by` | The conversation |
| `ParticipantsMentioned` | `message_id`, `by`, `participants` | Each mentioned participant's own channel |
| `MessageDeletedForParticipant` | `message_id`, `participant` | That participant's own channel |
| `MessageRestoredForParticipant` | `message_id`, `participant` | That participant's own channel |
| `MessageFlagged` | `message_id`, `by`, `reason` | Not broadcast |
| `MessageUnflagged` | `message_id`, `by` | Not broadcast |
| `ParticipantTyping` | `conversation_id`, `participant`, `typing` | The conversation, at once (not queued) |
| `PresenceChanged` | `participant`, `online`, `last_seen_at`, `online_until` | Every conversation the participant is in, at once (not queued), or through the queue when there are more than 100 |

`MessageSent`, `ConversationUpdated` and `BotReplyEnded` also carry `truncated: true` when the whole payload is more than Reverb accepts. `ParticipantsJoined`, `ParticipantsLeft` and `ParticipantsMentioned` are broadcast in several parts when they name too many people for one request; listeners in Rust still get one event. See [Live updates](../guides/live-updates.md).

A bot's [streamed reply](../guides/bots.md#streaming-replies) adds `BotReplyStarted`, `BotReplyStatus`, `BotReplyDelta` and `BotReplyEnded` on the conversation's channel. They are published straight to the broadcast connection and are not app events.

## Channels

| Channel | Who may subscribe | Events |
| --- | --- | --- |
| `chat.conversations.{id}.{channel_version}` | Members of the conversation | `MessageSent` (with the whole message), `MessageEdited`, `MessageUnsent`, `MessageRemoved`, `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`, `MessagePinned`, `MessageUnpinned`, `ParticipantsJoined`, `ParticipantsLeft`, `ConversationUpdated` (a new name or data), `ParticipantRoleChanged`, `ParticipantTyping`, `PresenceChanged`, and a bot's [streamed reply](../guides/bots.md#streaming-replies) |
| `chat.presence.{id}.{channel_version}` (presence) | Members of the conversation | Who has the conversation open, and client events (whispers) |
| `chat.participants.{kind}.{id}`, such as `chat.participants.user.42` (kind and id written with `broadcasting::channel_segment`, so `ada.l@example.com` becomes `ada=2El@example=2Ecom`) | That participant only | `ParticipantsJoined` and `ParticipantsLeft` for conversations they were added to or removed from, so an inbox can pick up a new conversation; `MessageDeletedForParticipant` and `MessageRestoredForParticipant`, so their other devices hide or show the message; `ParticipantsMentioned` when a message mentions them |

Channel names in Rust come from `musonza_chat::broadcasting` (`conversation_channel`, `presence_channel` and `participant_channel`), and `broadcasting::channels::<User>(channel)` registers who may subscribe. The [Live updates](../guides/live-updates.md) guide covers subscribing from the browser.
