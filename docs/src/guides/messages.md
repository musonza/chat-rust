# Messages

## Sending

```rust
use musonza_chat::OutgoingMessage;
use serde_json::json;

dm.send(&alice, "Hello").await?;                       // text
team.send(&bob, OutgoingMessage::text("Our new logo")
    .kind("image")                                     // your own message types
    .data(json!({ "url": url, "width": 512 })))        // any JSON, up to CHAT_MAX_DATA_BYTES
    .await?;
```

`send` takes anything that converts into an `OutgoingMessage`, so a `&str` or `String` works for plain text. The builder also takes [attachments](attachments.md), a [reply target](replies.md) and [mentions](mentions-and-pins.md). The sender must be a member, and sending moves the sender's own read position to their message.

## Reading and paging

Messages come newest first, as the reader can see them: messages from before they joined or cleared the conversation, and ones they deleted for themselves, are left out.

```rust
use musonza_chat::MessagePage;

let page = dm.messages_for(&bob, MessagePage::latest(25)).await?;
if let Some(oldest) = page.last() {
    let older = dm.messages_for(&bob, MessagePage::before(oldest.id, 25)).await?;
}
```

Paging is by cursor (`before` a message id), so new messages arriving while someone scrolls back never shift or repeat a page. See [Loading older messages on scroll](../recipes/infinite-scroll.md).

## Unread counts

```rust
use musonza_chat::total_unread;

let unread = dm.unread_count(&bob).await?;
dm.mark_read(&bob).await?;          // broadcasts MessagesRead to the conversation
let badge = total_unread(&bob).await?;   // across every conversation
```

Counts stop at 100 in each conversation (`MAX_UNREAD_COUNT`), so a long backlog doesn't slow the inbox down. Show 100 as "99+".

## Reactions

One of each reaction per person per message:

```rust
use musonza_chat::Message;

message.react(&bob, "👍").await?;
message.toggle_reaction(&bob, "🎉").await?;
message.unreact(&bob, "👍").await?;

let summary = message.reaction_summary(&bob).await?;        // [{ reaction, count, reacted }]
let ids: Vec<i64> = page.iter().map(|m| m.id).collect();
let by_message = Message::reaction_summaries(&ids, &bob).await?; // a whole page in one query
```

## Editing and unsending

Only the sender can edit or unsend, and only while still a member.

```rust
let mut mine = dm.send(&alice, "Helo").await?;
mine.edit(&alice, "Hello").await?;     // sets edited_at, broadcasts MessageEdited
mine.unsend(&alice).await?;            // empties it for everyone, keeps its place
```

Set `CHAT_EDIT_WINDOW_MINUTES` to limit how long after sending a message can be edited or unsent (default: no limit). An unsent message stays in the timeline with an empty `body`, no `data`, no reactions and `unsent_at` set, so clients can show "message unsent" in its place; it no longer counts as unread, bots never see it, and its attachments, pins and mentions are removed. Flags on it stay, but its text is gone, so moderators who need the text should act on [`MessageFlagged`](#removing-as-a-moderator) when it arrives.

## Deleting for one person

```rust
message.delete_for(&bob).await?;    // gone from Bob's messages and unread counts
message.restore_for(&bob).await?;   // undo
```

Everyone else still sees the message. Bob's other devices hear about it on his own channel (`MessageDeletedForParticipant`).

## Saving to notes

```rust
let copy = message.save_to_notes(&bob).await?;
let from = copy.saved_from.as_ref();   // conversation_id, message_id, sender() and sent_at of the original
```

This copies the message into Bob's [conversation with himself](conversations.md#a-conversation-with-yourself), which is started if he doesn't have one. The copy is an ordinary message from Bob with the same text, type, `data` and files. Reactions, mentions and the message it replied to aren't copied.

Bob can save any message he can see, his own included. Nobody else is told. The copy stays as it is when the original is edited, unsent or removed by a moderator, or when Bob leaves that conversation, so don't offer this where people expect an unsent message to be gone for good. Saving again makes another copy, with the text as it is then.

Over HTTP, `POST /conversations/{id}/messages/{message}/save` returns the copy. Its `saved_from_details` holds what your [participant details](participant-details.md) say about whoever sent the original, for a label such as "Saved from Alice".

## Flagging

One report per person, with an optional reason, never on your own messages:

```rust
message.flag(&bob, Some("spam")).await?;
message.unflag(&bob).await?;
let queue = Message::most_flagged(2, FlaggedPage::first(50)).await?; // flagged by 2+ people, most flagged first
// next page: FlaggedPage::before(last.cursor(), 50)
```

## Removing as a moderator

```rust
let removed = message.remove().await?;   // false if it was already removed
```

`remove` empties the message for everyone like an unsend (body, data, reactions, attachments, pins and mentions go) and sets `removed_at`, so clients can show "removed by a moderator" instead of "message unsent". Unlike `unsend` it checks nothing: not who sent it, whether they are still a member, or `CHAT_EDIT_WINDOW_MINUTES`. Who may moderate is up to your app, so call it only after your own check. Flags stay for the record, the message leaves `Message::most_flagged`, and `MessageRemoved` is broadcast without saying who removed it.

Listen for `MessageFlagged` to alert moderators. There is no moderation route, since who may moderate is up to the application: build one on `Message::most_flagged`, `message.flags()` and `message.remove()`.

The [moderation queue recipe](../recipes/moderation-queue.md) builds one.
