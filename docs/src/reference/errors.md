# Errors

Expected failures are `musonza_chat::ChatError` values. Each has an HTTP status attached, so a handler that returns `laravel::Result` can pass them on with `?` and the client gets a JSON error with the right status. The package's own routes check membership first and answer strangers with 404, so only members ever see the 403s.

| Variant | Status | When |
| --- | --- | --- |
| `NoParticipants` | 422 | A conversation was started with nobody in it |
| `InvalidDirectParticipants` | 422 | A direct conversation was started with nobody to talk to, or with more than two participants |
| `DirectConversationExists` | 409 | The pair already has a direct conversation; use `Conversation::find_or_start_direct` |
| `DirectConversationIsFixed` | 422 | Someone tried to add to or remove from a direct conversation |
| `NotAParticipant(who)` | 403 | The participant (as `kind:id`) is not a member |
| `NotAllowedToRemove` | 403 | `CHAT_MEMBER_REMOVAL` doesn't let this member remove that one |
| `NotAllowedToAdd` | 403 | Only admins may add members (`CHAT_MEMBER_REMOVAL=admins`) |
| `NotAllowedToAddParticipant(who)` | 403 | The app doesn't let this user [add that participant](../guides/participant-details.md#who-users-may-add) over HTTP |
| `NotAnAdmin` | 403 | Only admins may change roles |
| `NotAllowedToEditConversation` | 403 | Only admins may rename a group or replace its data |
| `EmptyMessage` | 422 | A message had neither a body nor an attachment |
| `InvalidReaction` | 422 | A reaction was empty or longer than 50 characters |
| `NotYourMessage` | 403 | Only the sender can edit or unsend a message |
| `MessageUnsent` | 422 | The message was unsent, so it can't be edited, replied to, reacted to, pinned or saved |
| `MessageNotFound` | 404 | The message to save, react to, pin or flag doesn't exist, or the person can't see it |
| `AlreadyInNotes` | 422 | The message to save is in the person's own notes to begin with |
| `EditWindowClosed` | 403 | The message is older than `CHAT_EDIT_WINDOW_MINUTES` |
| `CannotFlagOwnMessage` | 422 | Nobody can flag their own message |
| `InvalidFlagReason` | 422 | A flag reason was longer than 500 characters |
| `InvalidReplyTarget` | 422 | A reply named a message outside the conversation, one the sender can't see, or none |
| `TooManyAttachments(max)` | 422 | More than 10 files on one message |
| `AttachmentTooLarge(kb)` | 422 | A file was larger than `CHAT_ATTACHMENT_MAX_KB` |
| `InvalidParticipant(key)` | 422 | A participant's kind or id was empty, too long or held control characters |
| `UnknownParticipant(key)` | 422 | The resolver for the participant's kind didn't find them, or their kind has no resolver while others do |
| `ParticipantLookupFailed(kind)` | 503 | That kind's resolver failed, and it refuses changes while it can't check |
| `DataTooLarge { max_bytes }` | 422 | `data` was larger than `CHAT_MAX_DATA_BYTES` |
| `NameTooLong` | 422 | A conversation's name was longer than 255 characters |
| `MessageTypeTooLong` | 422 | A message's type was longer than 255 characters |
| `EmptySearch` | 422 | Search terms were blank |
| `SearchUnavailable` | 503 | The app's own search engine failed, and it doesn't leave searches to the database then |

The enum is `#[non_exhaustive]`: new variants may come in minor versions, so match it with a `_` arm. Methods return `laravel::Result`, so to inspect a failure, downcast the error:

```rust
use musonza_chat::ChatError;

match conversation.send(&alice, "").await {
    Ok(message) => { /* ... */ }
    Err(error) => match error.downcast_ref::<ChatError>() {
        Some(ChatError::EmptyMessage) => { /* ask for some text */ }
        _ => return Err(error),
    },
}
```
