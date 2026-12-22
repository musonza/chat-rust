# Coming from the PHP package

This crate is a redesign of [musonza/chat](https://github.com/musonza/chat) for Laravel for Rust, not a line-by-line port. The concepts carry over (conversations, participants, messages, reactions, read state, flags, bots), but several of them work differently, mostly so that large groups stay cheap and the routes are safe to expose to browsers.

| | PHP package | This crate |
| --- | --- | --- |
| Read state | One `chat_message_notification` row per recipient per message | A read position (`last_read_message_id`) per participant. Sending to a 500-person group writes 1 row, not 501 |
| Unread counts | Count notification rows | Count messages after the read position; the whole inbox in one grouped query |
| One DM per pair | Look up both users' conversations and intersect them, then insert (racy) | A unique `direct_key` column; the database refuses a duplicate even under concurrent requests |
| Clearing a conversation | Soft-delete every notification row for that user | One `cleared_through_message_id` value |
| Message author | Via the participation row, lost when someone leaves | `sender_type`/`sender_id` stored on the message |
| Paging | Offset pagination | Cursor paging by message id, stable as new messages arrive |
| Participants | Eloquent morph relation | `ParticipantRef` value plus a `Messageable` trait |
| New members | Could see the whole backlog as unread | Start at the moment they join (or see the history, marked read, with `CHAT_NEW_MEMBERS_SEE_HISTORY`) |
| Errors | Generic exceptions | Typed `ChatError` with HTTP statuses |
| Reaction summaries | One query per message | One query for a whole page, with whether the viewer reacted |
| HTTP routes | Participant passed in the request; no membership checks | Logged-in user only; members only |
| Removing members | Any member can remove anyone | Leave-only by default; `admins` (who then also control adding) or `any_member` by config |
| Encrypted bodies | `encrypt_messages` config | `CHAT_ENCRYPT_MESSAGES`, with the same `is_encrypted` hybrid mode, and a boot check for a missing key |
| Participant keys | Eloquent morphs with integer keys; every participant is a model in the app's database | Any id (integer, UUID or string), stored as text; participants can live outside the app, such as CRM contacts or phone numbers |
| Participant details | `getParticipantDetails()` per model, called once per participant | One batched resolver call per kind, which also checks the participant exists before they join, with optional caching, a per-kind choice to refuse or allow when it fails, and a stored snapshot so member lists need no lookup |
| Bots | Any model can be a participant; replying is up to the app | A `Bot` trait: the package decides when a bot is addressed and sends its reply from a queued job |
| Delete for one user | A flag on that user's notification row, which only exists for messages sent while they were a member | A row only when someone deletes; undoable; excluded from unread counts too |
| Attachments | A message type and your own `data`; storing files is up to the app | Files stored with the framework's storage, signed expiring links, images detected by content, deleted on unsend |
| Replies | Not supported | `reply_to_id`, reply counts for a page in one query, thread pages, and previews that respect hidden history |
| Editing and unsending | Not supported | The sender edits (`edited_at`) or unsends for everyone (a placeholder stays), with an optional time limit |
| Streaming bot replies | Not supported | `turn.stream()` shows a reply as it is written, then saves it once |
| Typing and online status | Not supported | Server-checked typing events that reach inboxes too, online status and last seen from heartbeats (shown only to people who share a conversation), and a presence channel per conversation for who has it open |
| Editing group details | Any member can rename a group or change its data | Admins only, and `data` is capped at `CHAT_MAX_DATA_BYTES` |
| Search | Not supported | Full-text search on PostgreSQL, MySQL and MariaDB, a word-match fallback on SQLite, or a search engine you plug in |
| Mentions | Not supported | Stored per mentioned member, with unread mention counts, a mentions feed and a broadcast to whoever was mentioned |
| Pins | Not supported | Pinned messages for everyone in a conversation, and conversations pinned to the top of one member's inbox |
| Offline notifications | Not supported | `UnreadMessages` by mail, SMS or Slack after a delay, one per burst of messages, with per-member muting |
| Flagging | A boolean on each recipient's notification row, no reason, nothing for moderators | One row per report with an optional reason, no flagging your own messages, `MessageFlagged` event, a most-flagged queue, and `remove()` for moderators |

## Moving an app across

- Your user model implements `Messageable` instead of using the `Messageable` trait on an Eloquent model. Any type can be a participant: pick a `kind` string per model, such as `"user"` or `"bot"`.
- Replace `Chat::conversation(...)->setParticipant(...)` chains with methods on `Conversation` that take the participant: `conversation.messages_for(&bob, ...)`, `conversation.mark_read(&bob)`.
- Replace offset pagination with `MessagePage::latest(n)` and `MessagePage::before(id, n)`.
- If your clients sent the participant in request bodies, drop that: the routes act as the logged-in user.
- Decide on `CHAT_MEMBER_REMOVAL`. The PHP behaviour is `any_member`; the default here is `leave_only`.
- The tables are new (`chat_*`, with a read position instead of notification rows), so moving existing data needs a one-off script. Set each participant's `last_read_message_id` to the newest message they had read.
