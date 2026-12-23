# Using this with a coding agent

If a coding agent such as Claude Code, Codex or Cursor writes code in your app, give it these docs and a few rules. The crate is young, and it shares its name with a PHP package that works differently, so an agent that goes from memory will guess wrong.

## What an agent can read

| File | What it holds |
| --- | --- |
| [`llms.txt`](../llms.txt) | An index of every page, with a line on each |
| [`llms-full.txt`](../llms-full.txt) | Every page in one Markdown file |
| Any page's address with `.md` in place of `.html` | That page as Markdown |
| [`openapi.yaml`](../openapi.yaml) | Every route, with its inputs, responses and errors, as OpenAPI 3.1 |

Cargo also keeps the crate's source on your machine, with its doc comments and `openapi.yaml`. It always matches the version you have installed, so it wins where these docs differ. This prints where it is:

```shell
cargo metadata --format-version 1 | jq -r '.packages[] | select(.name == "musonza-chat") | .manifest_path'
```

## Rules for your app's `AGENTS.md`

Paste this into the `AGENTS.md` (or `CLAUDE.md`) at the root of your app, then delete what doesn't apply and add your own choices, such as where the routes are mounted.

```markdown
## Chat (the `musonza-chat` crate)

Chat uses `musonza-chat` on `laravel-rust`. Both are new, and their APIs differ from the PHP versions. Look things up; don't write from memory or port PHP calls.

- Docs index: https://musonza.github.io/chat-rust/llms.txt (each page is Markdown). Routes: https://musonza.github.io/chat-rust/openapi.yaml.
- The installed source is the final word: find it with `cargo metadata`, under the package `musonza-chat`.
- The two crates move together: don't upgrade `laravel-rust` to a new minor version without a `musonza-chat` release built for it.

### Rust

- Go through the crate's methods (`Conversation::send`, `mark_read`, `add_participants_as` and so on). Never write to the `chat_*` tables directly: that skips the membership checks, events and broadcasts.
- A participant is a kind and an id. Keep each model's `kind` string (such as `"user"`) forever: it is stored on every row.
- `ParticipantId` is text. Parse it to get a key back: `User::find(who.id.parse::<i64>()?)`.
- When someone deletes their account, call `participants::anonymize` from a queued job. It can't be undone. Show participants of the kind `anonymized` as a deleted user.
- Methods ending in `_as` check that the person may do it. `add_participants`, `remove_participants`, `update_details`, `set_role_unchecked` and `Message::remove` check nothing, so call them only from trusted code or after your own check.
- `Conversation::send` needs a `mut` conversation, and the sender must be a member.
- Start direct conversations with `Conversation::find_or_start_direct`. Give groups `.created_by(&user)`, or they have no admin and nobody can rename them.
- Page with `MessagePage::latest(n)`, then `MessagePage::before(oldest_id, n)`. There are no offsets. Pages come newest first.
- Show messages with `messages_for(&viewer, ..)`, not a query of your own, which would include messages that person deleted, cleared or shouldn't see. If you do load messages yourself, call `Message::decrypt_all` before reading `body`.
- Mentions aren't parsed from the text. Add each one with `OutgoingMessage::mention`.
- Expected failures are `ChatError` values with an HTTP status, so pass them on with `?`. The enum is `#[non_exhaustive]`: match it with a `_` arm.
- Bot replies and unread notifications are queued jobs, so a queue worker must be running. On the `sync` queue, unread notifications go out at once instead of after their delay.

### Mobile apps and other token clients

- Mount the routes in `routing.api(...)` behind a token guard. `routing.channels(...)` needs a session, so also add a route of your own that takes a `Channels`. Working code: https://musonza.github.io/chat-rust/getting-started/mobile-apps.md.
- After every reconnect, and when the app returns to the screen, load what was missed, but only once the channels are subscribed again. Anything sent in between is lost otherwise.
- Clients other than Echo need full channel names: `private-chat.conversations.{id}.{channel_version}`, `presence-chat.presence.{id}.{channel_version}`.
- The crate doesn't send push notifications. Send them from the notifier given to `chat_notify_unread`.

### Browser

- Mount the routes behind login. They act as the logged-in user, so never send a sender or "current user" id.
- Participant ids are strings in JSON (`"messageable_id": "42"`), and in events they are `{ kind, id }`. Compare them as strings. Message and conversation ids are numbers.
- In requests, a plain participant id is of the logged-in user's kind. Name anyone else as `{ kind, id }`, and in a path add `?kind=`. Users can't add other kinds until the app allows it with `app.chat_participants().addable(kind, rule)`; use `by_anyone()` only when every user may see that kind's details.
- A message's kind is `type` in JSON and `kind` in Rust.
- Configure Echo with `namespace: false`, and listen for plain event names such as `MessageSent`.
- Send the `X-Socket-ID` header with every change, so the tab that made it doesn't hear it back. De-duplicate messages by id anyway, and keep them sorted by id: they can arrive out of order.
- A conversation's channels are `chat.conversations.{id}.{channel_version}` and `chat.presence.{id}.{channel_version}`, with the `channel_version` from the conversation's JSON. It goes up when members change. On `ParticipantsLeft` or `ParticipantsJoined` with another `channel_version`, subscribe again with the event's `channel_version`, then load the conversation and its newest messages. When a subscription is refused, load the conversation again and use the version it has now.
- `MessageEdited` has only the `message_id`. When `MessageSent` or `BotReplyEnded` has `truncated: true`, the message was too long to broadcast whole. In both cases, load it with `GET /conversations/{id}/messages?before={message id + 1}&limit=1`.
- Unread counts stop at 100: show 100 as "99+".
- Unsent and removed messages stay in the list with an empty `body`. Check `removed_at`, then `unsent_at`, and show a placeholder.
- Attachment `url`s expire. Don't store them; load the message again for a new one.
- A 404 on a conversation can mean the user isn't a member of it.
```

## Asking for a feature

The [recipes](../recipes/live-inbox.md) are complete features with their Rust and React code, so point the agent at the one closest to what you want:

> Add "Seen by" receipts to our chat screen. Follow https://musonza.github.io/chat-rust/recipes/read-receipts.md, using our own components.

Working on the crate itself rather than an app that uses it? Its repository has [an `AGENTS.md` of its own](https://github.com/musonza/chat-rust/blob/main/AGENTS.md).
