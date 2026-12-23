# Configuration

The package reads these from the environment (your `.env`) when the app starts, except [the two about the database](#database), which are read when the app is built. All are optional. In code, `laravel::config().section::<ChatConfig>()` gives you the parsed values.

## Database

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_TABLE_PREFIX` | `chat_` | What the names of the package's tables and indexes start with. Set it for the build, such as in `[env]` in `.cargo/config.toml`, and before the first migration. The app won't boot when it is set to something other than what the app was built with. See [Choose a table prefix](../getting-started/installation.md#choose-a-table-prefix-optional) |
| `CHAT_DATABASE_CONNECTION` | empty | The name of the database connection the package's tables are on. Empty means the app's default. Set it for the build and before the first migration, like the prefix. The app won't boot when it is set to something other than what the app was built with, or when the app doesn't define the connection. See [Use a separate database](../getting-started/installation.md#use-a-separate-database-optional) |

## Members

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_MEMBER_REMOVAL` | `leave_only` | Who may remove someone else from a group: `leave_only` (nobody; members can only leave), `admins`, or `any_member`. With `admins`, only admins may add people too. An unknown value stops the app from booting. See [Conversations and members](../guides/conversations.md#adding-and-removing-members) |
| `CHAT_NEW_MEMBERS_SEE_HISTORY` | `false` | Show people added to a group the messages sent before they joined (marked read). Off, they start at the moment they join |
| `CHAT_PARTICIPANT_META` | `true` | Keep a snapshot of each member's details (from their kind's resolver) on the membership, so lists show names without a lookup. See [Participants and details](../guides/participant-details.md#snapshots) |

## Messages

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_EDIT_WINDOW_MINUTES` | `0` | How long after sending a message its sender may edit or unsend it. `0` means no limit |
| `CHAT_MAX_DATA_BYTES` | `16384` | The largest `data` a conversation or message may carry, as JSON. Larger is refused with `DataTooLarge` (422). `0` means no limit |
| `CHAT_ENCRYPT_MESSAGES` | `false` | Encrypt message bodies at rest with `APP_KEY`. The app won't boot with it on and no usable key. See [Encryption at rest](../guides/encryption.md) |
| `CHAT_SEARCH_LANGUAGE` | `english` | The PostgreSQL text search configuration for [search](../guides/search.md), such as `simple` or `german`. Read when the migration builds the index. MySQL and SQLite ignore it |
| `CHAT_SEARCH_WITH_ENGINE` | `true` | Search with the engine the app registered with `app.chat_search_engine(..)`, if any. Off, searches use the database while the engine is still kept up to date |

## Attachments

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_ATTACHMENTS_DISK` | empty | The storage disk for files. Empty means the app's default disk (`FILESYSTEM_DISK`). Keep it private |
| `CHAT_ATTACHMENT_MAX_KB` | `10240` | The largest file, in kilobytes. `0` leaves only the app's own upload limit. A message carries at most 10 files |
| `CHAT_ATTACHMENT_URL_MINUTES` | `30` | How long a signed attachment link works |

## Broadcasting

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_BROADCAST` | `true` | Whether chat events go out over the app's broadcast connection at all |
| `CHAT_BROADCAST_MAX_BYTES` | `10000` | The largest request to send to the broadcast connection. Longer messages go out shortened, marked `truncated`, and long lists of people in several events. The default is Reverb's own limit; raise it together with `REVERB_MAX_REQUEST_SIZE`. `0` means no limit. See [Live updates](../guides/live-updates.md) |
| `CHAT_ONLINE_SECONDS` | `60` | How long someone counts as online after a heartbeat; clients send one about every half of this. See [Typing and online status](../guides/live-updates.md#typing-and-online-status) |

The connection itself is the framework's `BROADCAST_CONNECTION` (`discard` until you set it to `reverb`). Chat events are published by the request that makes the change, without waiting for a queue worker, unless you name a queue for them with `BROADCAST_QUEUE` or `BROADCAST_QUEUE_CONNECTION`. See [Live updates](../guides/live-updates.md).

## Unread notifications

| Variable | Default | Does |
| --- | --- | --- |
| `CHAT_NOTIFY_AFTER_MINUTES` | `10` | How long a message sits unread before its recipients are notified. Needs a real queue connection; `sync` ignores delays |
| `CHAT_NOTIFY_PREVIEWS` | `true` | Quote messages in notifications. Turn off to keep message text out of email, SMS and Slack |
| `CHAT_CONVERSATION_URL` | empty | A link put in notifications, with `{conversation}` for the id, such as `https://example.com/chat/{conversation}` |

These only matter once the app registers a notifier; see [Unread notifications](../guides/notifications.md).
