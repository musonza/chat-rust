# Hosting the demo

These steps put the demo on [Laravel Cloud](https://cloud.laravel.com), which runs Laravel for Rust apps directly. Any host that runs a Rust binary, a Postgres database, a Reverb server and a queue worker can run it too; the settings below are the same everywhere.

## Before you open it to the public

- **Anyone can be anyone.** The sign-in page lists the seeded people and lets a visitor pick one. That is the point of the demo, but it means visitors see and post as each other. With `DEMO_PUBLIC=true`, each visitor does that in a copy of their own.
- **Each visitor gets their own copy**, unless you set `DEMO_PRIVATE_COPIES=false`. Picking someone then makes a new set of the sample people and chats, which other visitors can't see, message or sign in to. "Get your private link" in the chat gives a link that opens the same copy in an incognito window or another browser, so people can still try live messages as two people. Anyone with the link can join that copy.
  - A network can make `DEMO_COPIES_PER_HOUR` copies an hour (default 10), and there can be `DEMO_MAX_COPIES` (default 2000) until the next reset. Past either limit, visitors share the seeded people and the chat says so.
  - Only the daily reset deletes copies, so turn that on too. A copy is about 11 KB in the database.
  - The mobile app's sign-in always uses the seeded people, never a copy.
- **It won't start without its guards.** With any `APP_ENV` other than `local`, every command, including `migrate`, stops with an error unless `DEMO_PUBLIC=true`. Don't get around it by hosting with `APP_ENV=local`.
- **Don't host with `.env.example` as it is.** It is for your own machine:
  - `APP_DEBUG=true` shows visitors the details of every server error. Set `APP_DEBUG=false`.
  - `REVERB_APP_SECRET=chat-demo-secret` is in this public file. Anyone who knows the secret can send fake live updates and listen to every conversation. Laravel Cloud sets its own `REVERB_*`; on any other host, make new ones (see [Elsewhere](#elsewhere)).
- **Strangers write things.** Set `DEMO_PUBLIC=true`. Then:
  - **No real uploads.** The chat screen never sends a file. It sends the file's name and size, and everyone sees a placeholder image or file card that says real uploads are off. The chat API refuses uploads outright (422), so nothing a visitor picks is stored or served. People running the demo locally keep real uploads.
  - **Profanity is masked** (`f***`) in message bodies and edits, group names, reactions and placeholder file names, using the [rustrict](https://crates.io/crates/rustrict) filter. It catches common spellings and dodges, not everything.
  - **Rate limits per person:** `DEMO_MESSAGES_PER_MINUTE` (default 20) for sending, editing and saving messages, and `DEMO_TYPING_PER_MINUTE` (default 30) for typing events. Past the limit the API answers 429 and the chat screen asks the visitor to slow down.
- **Reset the data daily** (`DEMO_RESET_DAILY=true`), so whatever slips through is gone by the next morning.
- **Claude costs money.** With `ANTHROPIC_API_KEY` set, every question to Ada is a paid API call. Set `ADA_HOURLY_LIMIT` so that, past that many answers in an hour, Ada falls back to her canned answers. With private copies, `DEMO_CLAUDE_PER_COPY` (default 5) also limits each copy per day, so one visitor can't use up everyone's hour. Leave the key out and Ada stays canned, for free.
- **No real email goes out.** The unread-message notifier only writes to the demo's own mailbox page.

## Laravel Cloud

1. **Create the app** from the `musonza/chat-rust` repository and set its root directory to `examples/demo`. The demo depends on the crate at `../..`, which is in the same checkout, so the build finds it. Cloud detects `laravel-rust` and builds with `npm ci --audit false && npm run build && cargo build --release`.
2. **Attach resources** to the environment:
   - A **Postgres** database. Cloud sets `DB_CONNECTION` and `DATABASE_URL`. The demo builds with the `database-postgres` feature already.
   - **Reverb** (WebSockets). Cloud sets `REVERB_*` and `VITE_REVERB_*`, which the build bakes into the front end.
3. **Add a managed queue** (**Add compute** on the canvas, then **Managed queue**; the smallest Flex size will do). Ada's replies and the unread-message emails are queued jobs, so without it Ada never answers. Cloud sets `QUEUE_CONNECTION=cloud` itself, so don't set it to anything else. Don't run `queue:work` on the App cluster instead: it asks the database for jobs every 3 seconds, which keeps the database awake, and paid for, whenever the app is.
4. **Turn on the scheduler**, which runs `schedule:work`, for the daily reset.
5. **Set the deploy command** to

   ```shell
   /var/www/bin/musonza-chat-demo migrate --force
   ```

   and, for the first deploy only, seed the people and conversations with `/var/www/bin/musonza-chat-demo db:seed --force` from the environment's command runner. After that the daily reset reseeds it.
6. **Set the environment variables** below and deploy.

### Letting it sleep

Nearly all the cost of a quiet demo is time spent awake, so check these:

- **App cluster**: turn on **Scale to zero**, with the shortest sleep timeout.
- **Postgres**: let it scale to zero after the shortest time offered, and set the smallest compute range, 0.25 to 0.25 compute units.
- **Reverb** has a flat monthly price. The smallest size is enough.

Every page view wakes the app and the database, a crawler's too, because sessions are in the database. Keep them there: the daily reset starts user ids over, and must end old sessions with them. A tab stops calling the server 5 minutes after its visitor last touched it, and that visitor then shows as offline until they come back.

### Environment variables

```shell
APP_ENV=production
APP_DEBUG=false
APP_KEY=                    # if Cloud didn't generate one: DEMO_PUBLIC=true musonza-chat-demo key:generate --show
APP_URL=https://<your-domain>

SESSION_DRIVER=database
BROADCAST_CONNECTION=reverb

CHAT_MEMBER_REMOVAL=admins
CHAT_NOTIFY_AFTER_MINUTES=1
CHAT_CONVERSATION_URL=https://<your-domain>/chat?conversation={conversation}
CHAT_ATTACHMENT_MAX_KB=2048

DEMO_RESET_DAILY=true
# Placeholders instead of uploads, masked profanity, and per-person limits.
DEMO_PUBLIC=true
DEMO_MESSAGES_PER_MINUTE=20
DEMO_TYPING_PER_MINUTE=30

# Optional: Ada with Claude, capped per hour.
ANTHROPIC_API_KEY=
ADA_HOURLY_LIMIT=30
```

### Uploads

With `DEMO_PUBLIC=true` nothing is uploaded, so there is nothing to keep. Without it, uploads go to the app's local disk. That is fine for a demo with one replica and a daily reset, but the files go away on each deploy, and a second replica wouldn't see the first one's files. To keep them, attach an Object Storage bucket, add the `s3` feature to `laravel-rust` in `Cargo.toml` and set `CHAT_ATTACHMENTS_DISK` to the bucket's disk name. (This path hasn't been tried with the demo yet.)

## Elsewhere

On a host without Laravel Cloud's integration, run four processes from the same build, pointed at the same Postgres database and `.env`:

```shell
musonza-chat-demo serve           # the web app
musonza-chat-demo reverb:start    # WebSockets
musonza-chat-demo queue:work      # Ada and the notifier
musonza-chat-demo schedule:work   # the daily reset
```

Use the environment variables above, `QUEUE_CONNECTION=database`, plus your own Reverb credentials in place of the ones in `.env.example`:

```shell
REVERB_APP_ID=              # any name
REVERB_APP_KEY=             # openssl rand -hex 16
REVERB_APP_SECRET=          # openssl rand -hex 32
```

Set them before `npm run build`, which puts the key (never the secret) into the front end as `VITE_REVERB_APP_KEY`.

Run `musonza-chat-demo migrate --force` on each deploy and `db:seed --force` once.
