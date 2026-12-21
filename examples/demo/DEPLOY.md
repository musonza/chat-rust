# Hosting the demo

These steps put the demo on [Laravel Cloud](https://cloud.laravel.com), which runs Laravel for Rust apps directly. Any host that runs a Rust binary, a Postgres database, a Reverb server and a queue worker can run it too; the settings below are the same everywhere.

## Before you open it to the public

- **Anyone can be anyone.** The sign-in page lists the seeded people and lets a visitor pick one. That is the point of the demo, but it means visitors see and post as each other.
- **Visitors can upload files.** Keep `CHAT_ATTACHMENT_MAX_KB` small and reset the data daily (`DEMO_RESET_DAILY=true`).
- **Claude costs money.** With `ANTHROPIC_API_KEY` set, every question to Ada is a paid API call. Set `ADA_HOURLY_LIMIT` so that, past that many answers in an hour, Ada falls back to her canned answers. Leave the key out and Ada stays canned, for free.
- **No real email goes out.** The unread-message notifier only writes to the demo's own mailbox page.

## Laravel Cloud

1. **Create the app** from the `musonza/chat-rust` repository and set its root directory to `examples/demo`. The demo depends on the crate at `../..`, which is in the same checkout, so the build finds it. Cloud detects `laravel-rust` and builds with `npm ci --audit false && npm run build && cargo build --release`.
2. **Attach resources** to the environment:
   - A **Postgres** database. Cloud sets `DB_CONNECTION` and `DATABASE_URL`. The demo builds with the `database-postgres` feature already.
   - **Reverb** (WebSockets). Cloud sets `REVERB_*` and `VITE_REVERB_*`, which the build bakes into the front end.
3. **Add a queue worker** on the App cluster running `queue:work`. Ada's replies and the unread-message emails are queued jobs, so without it Ada never answers.
4. **Turn on the scheduler**, which runs `schedule:work`, for the daily reset.
5. **Set the deploy command** to

   ```shell
   /var/www/bin/musonza-chat-demo migrate --force
   ```

   and, for the first deploy only, seed the people and conversations with `/var/www/bin/musonza-chat-demo db:seed --force` from the environment's command runner. After that the daily reset reseeds it.
6. **Set the environment variables** below and deploy.

### Environment variables

```shell
APP_KEY=                    # if Cloud didn't generate one: musonza-chat-demo key:generate --show
APP_URL=https://<your-domain>

SESSION_DRIVER=database
QUEUE_CONNECTION=database
BROADCAST_CONNECTION=reverb
# Broadcast right away instead of waiting behind Ada's jobs on the queue.
BROADCAST_QUEUE_CONNECTION=sync

CHAT_MEMBER_REMOVAL=admins
CHAT_NOTIFY_AFTER_MINUTES=1
CHAT_CONVERSATION_URL=https://<your-domain>/chat?conversation={conversation}
CHAT_ATTACHMENT_MAX_KB=2048

DEMO_RESET_DAILY=true

# Optional: Ada with Claude, capped per hour.
ANTHROPIC_API_KEY=
ADA_HOURLY_LIMIT=30
```

### Uploads

Uploads go to the app's local disk. That is fine for a demo with one replica and a daily reset, but the files go away on each deploy, and a second replica wouldn't see the first one's files. To keep them, attach an Object Storage bucket, add the `s3` feature to `laravel-rust` in `Cargo.toml` and set `CHAT_ATTACHMENTS_DISK` to the bucket's disk name. (This path hasn't been tried with the demo yet.)

## Elsewhere

On a host without Laravel Cloud's integration, run four processes from the same build, pointed at the same Postgres database and `.env`:

```shell
musonza-chat-demo serve           # the web app
musonza-chat-demo reverb:start    # WebSockets
musonza-chat-demo queue:work      # Ada and the notifier
musonza-chat-demo schedule:work   # the daily reset
```

Run `musonza-chat-demo migrate --force` on each deploy and `db:seed --force` once.
