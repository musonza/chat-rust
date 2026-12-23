# Conversations and members

A conversation is either **direct** (two participants, or one and themselves, fixed for life) or a **group** (any number, who can come and go). Participants are `ParticipantRef { kind, id }` values, so users, bots and any other model can share a conversation.

## Starting conversations

```rust
use musonza_chat::{Conversation, NewConversation};
use serde_json::json;

// One direct conversation per pair, enforced by a unique key in the database,
// so two requests racing to start the same DM can't make two.
let dm = Conversation::find_or_start_direct(&alice, &bob).await?;

// Groups
let mut team = NewConversation::group([&alice, &bob, &carol])
    .name("Launch team")
    .created_by(&alice)                 // first admin
    .data(json!({ "topic": "Q1 launch" }))
    .start()
    .await?;

// Public groups can be listed for anyone to discover
let open = NewConversation::group([&alice]).name("Help").public().start().await?;
let directory = Conversation::public(ConversationPage::latest(50)).await?;
if let Some(last) = directory.last() {
    let more = Conversation::public(ConversationPage::before(last.cursor(), 50)).await?;
}
```

`NewConversation::direct(&a, &b).start()` fails with `ChatError::DirectConversationExists` when the pair already has one; `find_or_start_direct` returns the existing one instead.

### A conversation with yourself

Give the same participant twice for a place to keep notes, links and files:

```rust
let mut notes = Conversation::find_or_start_direct(&alice, &alice).await?;
notes.send(&alice, "Book the flights").await?;
```

Over HTTP, send the user's own id: `POST /conversations` with `{"participant_ids": [1], "direct": true}`. Each participant has one, and Alice is its only member. Her own messages never count as unread and never notify her. Everything else works as in any conversation, including search, attachments and live updates on her other devices.

To copy a message there from another conversation, use [`save_to_notes`](messages.md#saving-to-notes).

To label it in your interface, look for a direct conversation (`direct_key` is set) with a `participant_count` of 1. Members can't leave a direct conversation, so one between two people always has both.

## Per-member state

Each member has their own read position, archive flag, mute and pin, kept on their `Participant` row:

```rust
team.mark_read(&bob).await?;
team.clear(&bob).await?;            // hide the history so far, for Bob only
team.archive(&bob).await?;          // moves to Bob's archived inbox until unarchived
team.unarchive(&bob).await?;
team.mute(&bob, None).await?;       // no unread notifications except mentions; Some(until) to expire
team.pin_for(&bob).await?;          // top of Bob's inbox

let me = team.participation(&bob).await?;   // Option<Participant>
let everyone = team.participants().await?;
let first = team.participants_page(ParticipantPage::first(100)).await?;  // for groups that can grow large
let count = team.participant_count().await?;
```

## Renaming a group

```rust
use musonza_chat::ConversationChanges;

team.update_details_as(&alice, ConversationChanges::new().name("Launch crew")).await?;
```

## Adding and removing members

By default members can only leave a group; nobody can remove someone else. Set `CHAT_MEMBER_REMOVAL` to change that:

| Value | Who can remove another member | Who can add people |
| --- | --- | --- |
| `leave_only` (default) | Nobody | Any member |
| `admins` | Admins of the conversation. Whoever starts a group (`NewConversation::created_by`, or the user who calls `POST /conversations`) is its first admin, and admins can promote others | Admins only, so a removed member can't be added straight back by a friend |
| `any_member` | Any member, as in the PHP package | Any member |

An unknown value stops the app from booting. In code, `conversation.remove_participant_as(&actor, &target, rule)` and `conversation.add_participants_as(&actor, &people, rule)` apply the rule, while `remove_participants` and `add_participants` are unchecked for the app's own trusted code.

People added to a group start at the moment they join: messages sent before then are hidden from them, as if they had cleared the conversation. Someone removed and added back doesn't see what was said while they were out. Set `CHAT_NEW_MEMBERS_SEE_HISTORY=true` to show new members the whole history instead (it is still marked read).

Only admins can rename a group or replace its `data`: `conversation.update_details_as(&actor, ConversationChanges::new().name("Trip"))` checks, and `update_details` is unchecked for trusted code. In a direct conversation either person may. A group started without `created_by`, or whose admins have all left, has no admin, so only your own code can change it; promote someone with `set_role_unchecked` if you need to.

The `data` of a conversation or message may be at most `CHAT_MAX_DATA_BYTES` as JSON (default 16384, 16 KiB; `0` for no limit). Larger values are refused with `ChatError::DataTooLarge` (a 422 from the routes), whether they come through the routes or your own code.

Without a [resolver](participant-details.md#resolvers-who-exists-and-who-they-are) for a participant's kind, the routes accept any id of that kind, whether or not it belongs to someone. Register one to refuse unknown ids. By default users can add anyone of their own kind and nobody of another; [`addable`](participant-details.md#who-users-may-add) rules change both. Nobody is asked whether they want to be added, so rate-limit conversation creation.

To apply the configured rule in your own handlers, read it from the config:

```rust
use musonza_chat::{ChatConfig, Role};

let rule = laravel::config().section::<ChatConfig>().removal()?;
team.add_participants_as(&alice, &[dave.participant_ref()], rule).await?;
team.remove_participant_as(&alice, &carol, rule).await?;
team.set_role_as(&alice, &bob, Role::Admin).await?;
```
