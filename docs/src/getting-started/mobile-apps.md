# Use it from a mobile app

The JSON API isn't tied to the browser. An iOS, Android, Flutter or React Native app can use the same routes and hear the same live updates as a web page, and people on both can share conversations. The [demo](demo.md) is a web app only because that is the easiest thing to run; it is one client of the API, not a requirement.

A few things differ from the browser setup in [The JSON API and live updates](api-and-live-updates.md):

| | Web page | Mobile app |
| --- | --- | --- |
| Signing in | Session cookie and CSRF token | A token your app issues, sent as `Authorization: Bearer ...` |
| Where the routes go | `routing.web(...)` | `routing.api(...)`, which has no sessions or CSRF check |
| Authorizing channels | `POST /broadcasting/auth`, added by `routing.channels(...)` | A route of your own behind the token guard |
| When the app is closed | Email, SMS or Slack | Push notifications, sent by your app |

The package brings the routes, the channels and the hook that says who has unread messages. Tokens and push delivery belong to your app, since they depend on your users table and your push service. This page has working code for both.

[`examples/mobile`](https://github.com/musonza/chat-rust/tree/main/examples/mobile) is a small Flutter app that follows this page, and the [demo](demo.md) is a server for it. The Rust on this page is the demo's.

## 1. Issue tokens

Keep one row per signed-in phone, with a hash of its token and, later, the id that push notifications go to:

```rust
// database/migrations/2026_12_23_000001_create_devices_table.rs
use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("devices", |table| {
            table.id();
            table.foreign_id("user_id").constrained().cascade_on_delete();
            table.string("name");
            table.string("token_hash").unique();
            table.string("push_id").nullable().unique();
            table.timestamps();
        })
        .await
}
```

```rust
// src/models/device.rs
use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Device {
    pub id: u64,
    pub user_id: u64,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    #[serde(skip)]
    pub push_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
```

A [request guard](https://github.com/laravel/rust-framework/blob/0.x/docs/authentication.md#stateless-authentication) turns a token into a user. The hashing needs `cargo add sha2 hex`:

```rust
// src/http/guards.rs
use laravel::auth::RequestGuard;
use laravel::container::singleton;
use laravel::prelude::*;
use sha2::{Digest, Sha256};

use crate::models::{Device, User};

/// What is stored for a token, so a leaked database doesn't leak logins.
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

#[singleton]
pub struct ApiTokens;

impl RequestGuard for ApiTokens {
    type User = User;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<User>> {
        let Some(token) = request.bearer_token() else {
            return Ok(None);
        };
        let Some(device) = Device::first_where(Device::token_hash.eq(hash_token(token))).await? else {
            return Ok(None);
        };
        let user = User::find(device.user_id).await?;
        request.extensions_mut().insert(device); // for the handlers below
        Ok(user)
    }
}
```

The app trades an email and password for a token, and gives it up when it signs out:

```rust
// src/http/handlers/devices.rs
use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::http::NoContent;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use laravel::str;
use laravel::validation::{ValidRequest, invalid};
use serde_json::{Value, json};

use crate::http::guards::hash_token;
use crate::models::{Device, User};

#[laravel::input]
#[validate(anyone)]
pub struct SignIn {
    #[validate(required, email)]
    email: String,
    #[validate(required)]
    password: Password,
    #[validate(required, max_length(255))]
    device_name: String,
}

/// Checks the password and answers with a token, shown only this once.
pub async fn store(auth: Auth<User>, form: ValidRequest<SignIn>) -> laravel::Result<Json<Value>> {
    // By email too, since a mobile network can put thousands of people behind
    // one address.
    let key = format!("sign-in:{}|{}", form.email.to_lowercase(), form.request().ip());
    rate_limit::attempt(&key, Limit::per_minute(5)).await??;

    let Some(user) = auth.validate(&form.email, &form.password).await? else {
        invalid!(email => "These credentials do not match our records.");
    };

    let token = str::random(40);
    create!(Device {
        user_id: user.id,
        name: &form.device_name,
        token_hash: hash_token(&token),
    })
    .await?;

    Ok(Json(json!({ "token": token, "user_id": user.id.to_string() })))
}

#[laravel::input]
#[validate(authenticated)]
pub struct PushId {
    #[validate(required, max_length(4096))]
    push_id: String,
}

/// Remembers where to send this phone's push notifications.
pub async fn update(form: ValidRequest<PushId>) -> laravel::Result<NoContent> {
    let mut device = current(form.request())?;

    // A phone keeps its id when someone else signs in on it.
    Device::query()
        .filter(Device::push_id.eq(&form.push_id) & Device::id.ne(device.id))
        .update()
        .push_id(None::<String>)
        .await?;
    update!(device {
        push_id: Some(form.push_id.clone())
    })
    .await?;

    Ok(NoContent)
}

/// Signs this phone out. Its token stops working and it gets no more pushes.
pub async fn destroy(request: Request) -> laravel::Result<NoContent> {
    current(&request)?.delete().await?;

    Ok(NoContent)
}

/// The device whose token the request carries, from the guard.
fn current(request: &Request) -> laravel::Result<Device> {
    request
        .extension::<Device>()
        .cloned()
        .ok_or_else(|| laravel::abort(401))
}
```

Have the app keep the token in the iOS Keychain or in storage protected by the Android Keystore, not in plain preferences.

## 2. Mount the routes and the channels

```rust
// src/routes/api.rs
use laravel::auth::Authenticate;
use laravel::broadcast::Channels;
use laravel::cookie::EncryptCookies;
use laravel::http::middleware::Throttle;
use laravel::prelude::*;
use laravel::session::StartSession;

use crate::http::guards::ApiTokens;
use crate::http::handlers::devices;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.prefix("/mobile").group(|route| {
        // `auth.validate` needs a session, which API routes don't have.
        route
            .middleware((
                Throttle::per_minute(60).bucket("sign-in"),
                EncryptCookies::default(),
                StartSession,
            ))
            .group(|route| {
                route.post("/devices", devices::store);
            });

        route.middleware(Authenticate::via::<ApiTokens>()).group(|route| {
            route.put("/devices/current", devices::update);
            route.delete("/devices/current", devices::destroy);

            route.prefix("/chat").group(|route| {
                musonza_chat::http::routes::<User>(route);
            });

            // Who may listen to which channel, for clients with a token.
            let mut channels = Channels::default();
            musonza_chat::broadcasting::channels::<User>(&mut channels);
            route.post("/broadcasting/auth", channels);
        });
    });
}
```

```rust
// src/app.rs
.with_routing(|routing, _| {
    routing
        .web(routes::web::routes)
        .api(routes::api::routes)              // adds the /api prefix
        .channels(routes::channels::routes);   // only for a web front end
})
```

The chat API is now at `/api/mobile/chat`, and works beside a web front end that has it at `/api/chat`:

```shell
curl https://example.com/api/mobile/devices \
    -H 'Accept: application/json' \
    -d email=alice@example.com -d password=secret -d device_name="Alice's phone"

curl https://example.com/api/mobile/chat/conversations \
    -H 'Accept: application/json' -H 'Authorization: Bearer <token>'
```

Always send `Accept: application/json`, so errors come back as JSON and a missing or old token gives a 401 instead of a redirect to a login page.

[`openapi.yaml`](../openapi.yaml) already describes the routes with bearer tokens. Set its server URL to where you mounted them, and an OpenAPI generator can write a Swift, Kotlin, Dart or TypeScript client for you. [HTTP routes](../reference/http-routes.md) lists them all.

### Reach it from a phone

While you develop, `localhost` on a phone is the phone. Three things need your computer's address instead, such as `192.168.1.20` (an Android emulator reaches the computer at `10.0.2.2`):

- **The server listens only on your computer** unless you start it with `serve --host 0.0.0.0`. Reverb already listens on every address.
- **`APP_URL`** goes into the links to photos and files, so with `http://localhost:8000` they don't load on the phone.
- **The app's own settings**, for the API and for Reverb. The server's `REVERB_HOST` can stay `localhost`: that is where the server publishes.

iOS and Android refuse plain `http://` and `ws://` by default, so allow them in debug builds only, or use an HTTPS tunnel. Flutter's own HTTP client and WebSockets aren't covered by that rule, but a release build of a Flutter app for Android needs the `INTERNET` permission in its main manifest: the template adds it only for debugging. Android 17 also asks people before an app that targets it may [reach the local network](https://docs.flutter.dev/platform-integration/android/local-network-permission).

## 3. Hear live updates

Reverb speaks the Pusher protocol, so use a Pusher client that lets you set the host. Set up Reverb as for [the browser](api-and-live-updates.md#authorize-the-channels), then give the client three things:

- Your Reverb host, port and app key. The key is public; never ship `REVERB_APP_SECRET`.
- `https://example.com/api/mobile/broadcasting/auth` as the channel authorization endpoint, with the `Authorization` header. The browser's `/broadcasting/auth` looks for a session, so it answers 403 to a token.
- Full channel names. Echo adds the `private-` and `presence-` prefixes for you; other clients don't: `private-chat.conversations.12.0`, `private-chat.participants.user.42`, `presence-chat.presence.12.0`. The last number in a conversation's channels is its `channel_version`, from the routes.

With `pusher-js`:

```ts
import Pusher from 'pusher-js';

const pusher = new Pusher(REVERB_APP_KEY, {
    cluster: '', // required by the client, unused with wsHost
    wsHost: 'ws.example.com',
    wssPort: 443,
    forceTLS: true,
    enabledTransports: ['ws', 'wss'],
    channelAuthorization: {
        endpoint: 'https://example.com/api/mobile/broadcasting/auth',
        transport: 'ajax',
        headersProvider: () => ({ Authorization: `Bearer ${token}` }),
    },
});

const channel = pusher.subscribe(`private-chat.conversations.${id}.${channelVersion}`);
channel.bind('MessageSent', (event) => {
    // event.message, event.sender, event.attachments
});
```

| Platform | Client | Host | Token |
| --- | --- | --- | --- |
| iOS | [pusher-websocket-swift](https://github.com/pusher/pusher-websocket-swift) | `host: .host("ws.example.com")` | `authMethod: .authRequestBuilder(...)` |
| Android | [pusher-websocket-java](https://github.com/pusher/pusher-websocket-java) | `PusherOptions.setHost(...)` | `HttpChannelAuthorizer.setHeaders(...)` |
| React Native | [pusher-js](https://github.com/pusher/pusher-js), imported from `pusher-js/react-native` | `wsHost` | `channelAuthorization`, as above |
| Flutter | [dart_pusher_channels](https://pub.dev/packages/dart_pusher_channels), a community package | `PusherChannelsOptions.fromHost(...)` | `EndpointAuthorizableChannelTokenAuthorizationDelegate` |

Check two of these before you commit to them. Pusher's own React Native and Flutter packages document no way to set a host, so they may only reach Pusher's servers. `pusher-js` still ships its React Native build (8.6), but marks it deprecated. Avoid `pusher_reverb_flutter` 0.0.11: its `disconnect()` throws while channels are subscribed, which is what an app does each time it leaves the screen.

With `dart_pusher_channels` (1.3):

```dart
final client = PusherChannelsClient.websocket(
  options: const PusherChannelsOptions.fromHost(
    scheme: 'wss',
    host: 'ws.example.com',
    port: 443,
    key: reverbAppKey,
  ),
  // Without `retry()` the client gives up after a failed connection.
  connectionErrorHandler: (error, trace, retry) => retry(),
);

final channel = client.privateChannel(
  'private-chat.conversations.$id.$channelVersion',
  authorizationDelegate:
      EndpointAuthorizableChannelTokenAuthorizationDelegate.forPrivateChannel(
        authorizationEndpoint: Uri.parse(
          'https://example.com/api/mobile/broadcasting/auth',
        ),
        headers: {
          'Accept': 'application/json',
          'Authorization': 'Bearer $token',
        },
      ),
);
channel.bind('MessageSent').listen((event) {
  final data = jsonDecode(event.data as String); // JSON inside the JSON
  // data['message'], data['sender'], data['attachments']
});

// On every connection, not only the first.
client.onConnectionEstablished.listen((_) => channel.subscribe());
client.connect();
```

The Swift, Java and Dart clients hand you an event's data as a string of JSON to decode; `pusher-js` decodes it for you.

Event names and payloads are the same as in the browser; see [Events and channels](../reference/events.md).

A few things to handle in the app:

- **Very long messages arrive cut short**, with `truncated: true` in the event, because Reverb limits the size of a broadcast. Show what came, then load the whole message with `GET /conversations/{id}/messages?before={message id + 1}&limit=1`.
- **`MessageEdited` comes without the text.** Load the message the same way, if the app shows it.
- **A conversation changes channels when members change.** On `ParticipantsLeft` or `ParticipantsJoined`, or when a channel is refused, load the conversation, subscribe with the `channel_version` it has now, and then load what was missed. See [When members change](../guides/live-updates.md#when-members-change).
- **Messages can arrive out of order** when two are sent at almost the same moment. Keep them sorted by `id`.
- **`MessageSent` lists files without links**, since links expire. When `attachments` isn't empty, load the message the same way.
- **Someone who sends a message has read the ones before it**, and no `MessagesRead` comes for that. Move their read position to the new message's `id` too.
- **Authorizing a channel is a request that can fail** like any other on a phone. Subscribe again after a few seconds, or that conversation stays silent.

Send the client's socket id as `X-Socket-ID` with each change so the phone that made it doesn't hear it back. If you set `REVERB_APP_ALLOWED_ORIGINS`, note that native apps usually send no `Origin` header, and any list other than `*` refuses them.

## 4. Send push notifications

A phone drops its WebSocket soon after the app leaves the screen, so new messages have to arrive as push notifications. The package already works out who hasn't read what, leaves out people who muted the conversation (unless they are mentioned) and calls a notifier you register. [Unread notifications](../guides/notifications.md) uses it for email; here it sends a push through [Firebase Cloud Messaging](https://firebase.google.com/docs/cloud-messaging/send/v1-api), which delivers to both Android and iOS.

Firebase addresses a phone by its Firebase installation id. Registration tokens, which most tutorials still use, are [deprecated](https://firebase.google.com/docs/cloud-messaging/migrate/tokens-to-fids). In the app:

1. Turn installation ids on: `firebase_messaging_installation_id_enabled` set to `true` in `AndroidManifest.xml`, and `FirebaseMessagingInstallationIdEnabled` in `Info.plist`.
2. For iOS, add the Push Notifications capability in Xcode and upload your APNs key in the Firebase console.
3. After signing in, ask for permission, listen for the id, then register. Send the id with `PUT /api/mobile/devices/current` as `push_id`, every time the SDK reports one. In Flutter:

```dart
final messaging = FirebaseMessaging.instance;
await messaging.requestPermission();
messaging.onRegistered.listen(
  (id) => api.send('PUT', '/devices/current', {'push_id': id}),
);
await messaging.register();
```

On the server, `cargo add gcp_auth` signs in to Firebase for you:

```rust
// src/chat/push.rs
use gcp_auth::{CustomServiceAccount, TokenProvider};
use laravel::http::client;
use laravel::model::update;
use musonza_chat::UnreadMessages;
use serde_json::json;
use tokio::sync::OnceCell;

use crate::config::services::Firebase;
use crate::models::Device;

pub async fn notify(unread: UnreadMessages) -> laravel::Result<()> {
    if unread.recipient.kind != "user" {
        return Ok(());
    }
    let user_id = unread.recipient.id.parse::<u64>()?;
    let devices = Device::query()
        .filter(Device::user_id.eq(user_id) & Device::push_id.is_not_null())
        .get()
        .await?;

    for device in devices {
        // Report a failure instead of returning it, so one bad phone doesn't
        // make the job run again and notify the others twice.
        if let Err(error) = push(device, &unread).await {
            laravel::report(error);
        }
    }

    Ok(())
}

/// Sends through Firebase, which reaches iPhones as well as Android.
async fn push(mut device: Device, unread: &UnreadMessages) -> laravel::Result<()> {
    let config = laravel::config();
    let project = &config.section::<Firebase>().project;
    let preview = unread.messages.last().map(|message| message.body.as_str());
    let text = preview
        .filter(|body| !body.is_empty())
        .unwrap_or("Open the app to read it");

    let response = client::post(format!(
        "https://fcm.googleapis.com/v1/projects/{project}/messages:send"
    ))
    .token(firebase_access_token().await?)
    .json(json!({
        "message": {
            "fid": device.push_id,
            "notification": { "title": unread.subject(), "body": text },
            // Values must be strings. The app opens this conversation on a tap.
            "data": { "conversation_id": unread.conversation.id.to_string() },
        },
    }))
    .await?;

    if response.status() == 404 {
        // The app was uninstalled, or its id was replaced.
        update!(device {
            push_id: None::<String>
        })
        .await?;
        return Ok(());
    }
    response.ensure_successful()?;

    Ok(())
}

/// A short-lived token for Firebase, kept until it is about to expire.
async fn firebase_access_token() -> laravel::Result<String> {
    static ACCOUNT: OnceCell<CustomServiceAccount> = OnceCell::const_new();

    let account = ACCOUNT
        .get_or_try_init(async || {
            let config = laravel::config();
            CustomServiceAccount::from_file(&config.section::<Firebase>().credentials)
        })
        .await?;
    let token = account
        .token(&["https://www.googleapis.com/auth/firebase.messaging"])
        .await?;

    Ok(token.as_str().to_owned())
}
```

`Firebase` is a config section of your own. Create the key under Project settings > Service accounts in the Firebase console, and keep the file out of your repository:

```rust
// src/config/services.rs
#[derive(Clone, Section)]
pub struct Firebase {
    #[env("FIREBASE_PROJECT", default = "")]
    pub project: String,
    /// The path of the service account's JSON key.
    #[env("FIREBASE_CREDENTIALS", default = "")]
    pub credentials: String,
}
```

Register the notifier, and have it run at once instead of after ten minutes:

```rust
// src/app.rs
use musonza_chat::RegistersUnreadNotifier;

.with_services(|app| {
    app.chat_notify_unread(chat::push::notify);
})
```

```shell
# .env
FIREBASE_PROJECT=my-project
FIREBASE_CREDENTIALS=/etc/secrets/firebase.json
CHAT_NOTIFY_AFTER_MINUTES=0   # as soon as a queue worker picks it up
```

Good to know:

- Each new message can now cause a push, also for someone who has the conversation open, because it goes out before they have read it. While your app is on screen, Firebase shows no notification [by default](https://firebase.google.com/docs/cloud-messaging/flutter/receive-messages), on either platform, so there is nothing to hide. If you turn that on or show one yourself, leave out the conversation that is open.
- A tap reaches the app in two ways: `onMessageOpenedApp` when it was in the background, and `getInitialMessage()` when the tap started it. Handle both, and wait for the inbox before opening the conversation.
- There is one notifier and one delay. To push at once and also email people who still haven't read a message an hour later, push from a listener on [`MessageSent`](../reference/events.md#listening-in-rust) and keep the notifier for the email. A listener has to skip the sender and muted members itself.
- With `CHAT_NOTIFY_PREVIEWS=false`, message bodies are empty and the push says "Open the app to read it". Do this if message text shouldn't pass through Google's and Apple's servers.

## 5. Catch up when the app comes back

Broadcasts aren't stored: whatever happens while the app is in the background is missed. So is whatever happens while the connection is down with the app on screen, as in a tunnel, or when the phone moves from Wi-Fi to mobile data. Do this when the app returns to the screen, and after every reconnect:

1. Connect the socket and subscribe again.
2. **Wait until the channels are subscribed**, then load. A message sent after you load and before you are subscribed would otherwise never show up. Load once right away too, so the app works while it can't reach Reverb.
3. Load `GET /conversations` for the inbox and its unread counts, and `GET /presence` for who is online, since `PresenceChanged` only tells you what changes.
4. Load the newest page of the open conversation, and keep going back with `before` until you reach a message you already have. Merge by message id. After a long absence that can be thousands of messages, so past a few pages forget the old ones and load them again as the person scrolls. `GET /conversations/{id}/participants` has everyone's read positions.
5. Send `POST /conversations/{id}/read` if the conversation is on screen.

While the app is open, send `POST /presence` about every 25 seconds. When it goes to the background, send `DELETE /presence`, so others see the person as offline, and disconnect the socket.

A phone can lose its network without the socket noticing. Have the client ping the server when nothing arrives, and reconnect without an answer (`activityDurationOverride` in `dart_pusher_channels`, `activityTimeout` in the Pusher clients).

An edit or an unsend of an older message leaves its id as it was, so replace the messages you have stored with the ones you load, and reload older pages as the person scrolls to them.

Mobile connections also drop in the middle of a request. A message whose response was lost may have been saved, and sending it again makes a second one. Put an id of your own in the message's `data` (such as `{ "client_id": "..." }`) and look for it in the newest page before you retry. In a form with files, that field is `data[client_id]`; a string of JSON in `data` is stored as a string.

## Photos and files

Send files as `multipart/form-data` with `files[]`, as in the browser. Two things come up on phones:

- **iPhone photos** are often HEIC, which counts as a file, not an image, so it is offered as a download without a preview. Convert photos to JPEG first. This also helps them fit the limit of 10 MB a file (`CHAT_ATTACHMENT_MAX_KB`).
- **Links expire.** An attachment's `url` is signed and works without the token, so leave the `Authorization` header off. The link starts with the server's `APP_URL`, whatever address the phone used. It stops working after 30 minutes, so cache the file rather than the link, and load the message again for a new one. `MessageSent` lists attachments without links for the same reason.

## Signing out

Call `DELETE /presence`, then `DELETE /api/mobile/devices/current`, and disconnect the socket. Deleting the token stops new requests and pushes, but a socket that is already subscribed keeps listening until it closes. A request that was still under way comes back as a 401; don't let it sign out whoever signs in next.
