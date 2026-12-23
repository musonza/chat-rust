# The JSON API and live updates

A chat screen needs two things from your app: routes to load and send messages, and a WebSocket to hear about changes. The package brings both, for web pages and mobile apps alike. This page sets them up for a web page; [Use it from a mobile app](mobile-apps.md) has the version with tokens.

## Mount the routes

The routes act as the logged-in user, so mount them behind your own authentication, under any prefix:

```rust
// src/routes/web.rs
use laravel::auth::Authenticate;
use laravel::prelude::*;

use crate::models::User;

pub fn routes(route: &mut Router) {
    route.middleware(Authenticate).group(|route| {
        route.prefix("/api/chat").group(|route| {
            musonza_chat::http::routes::<User>(route);
        });
    });
}
```

Mounted in the web group, as here, they use the session and its CSRF protection, which suits a single-page front end on the same domain. For a mobile app, mount them in `routing.api(...)` behind [token authentication](mobile-apps.md#1-issue-tokens) instead.

Now `GET /api/chat/conversations` returns the inbox, `POST /api/chat/conversations/{id}/messages` sends, and so on. Clients never say who they are: the sender is always the logged-in user, and anyone who isn't a member of a conversation gets a 404. [HTTP routes](../reference/http-routes.md) lists every route, and [`openapi.yaml`](../openapi.yaml) describes them for Swagger UI or a client generator.

## Authorize the channels

Every change is broadcast on private channels after it commits. Register the package's authorization with your app's channels, using the same user type:

```rust
// src/routes/channels.rs
use laravel::broadcast::Channels;

use crate::models::User;

pub fn routes(channel: &mut Channels) {
    musonza_chat::broadcasting::channels::<User>(channel);
}
```

```rust
// src/app.rs
.with_routing(|routing, _| {
    routing
        .web(routes::web::routes)
        .channels(routes::channels::routes);
})
```

`routing.channels(...)` answers at `POST /broadcasting/auth` in the web group, so it needs a session. A client that signs in with a token gets a 403 there; give it a route of its own, in `routing.api(...)`:

```rust
// src/routes/api.rs
use laravel::broadcast::Channels;

route.middleware(Authenticate::via::<ApiTokens>()).group(|route| {
    let mut channels = Channels::default();
    musonza_chat::broadcasting::channels::<User>(&mut channels);
    route.post("/broadcasting/auth", channels); // POST /api/broadcasting/auth
});
```

`ApiTokens` is a guard you write; [Use it from a mobile app](mobile-apps.md#1-issue-tokens) has one.

Then set up Reverb in `.env`:

```shell
BROADCAST_CONNECTION=reverb
REVERB_APP_ID=my-app
REVERB_APP_KEY=my-app-key
REVERB_APP_SECRET=my-app-secret
REVERB_HOST=localhost
REVERB_PORT=8080
REVERB_SCHEME=http
```

and run the WebSocket server with `laravel reverb:start`. The [broadcasting guide](https://github.com/laravel/rust-framework/blob/0.x/docs/broadcasting.md) has the details.

A new app's `.env` has `BROADCAST_CONNECTION=log`, which writes broadcasts to the app's log, with the text of new messages unless [encryption](../guides/encryption.md) is on, so change it before you go live. Without the variable, broadcasts are discarded. Each live update is published by the request that causes it, so it never waits behind slower queued work such as a bot's reply. If Reverb is down then, the change still succeeds; see [Live updates](../guides/live-updates.md).

## Listen in the browser

Configure Laravel Echo for Reverb with `namespace: false`, since chat events broadcast under their plain names (`MessageSent`, with no namespace in front):

```ts
import { configureEcho } from '@laravel/echo-react';

configureEcho({
    broadcaster: 'reverb',
    key: import.meta.env.VITE_REVERB_APP_KEY,
    wsHost: import.meta.env.VITE_REVERB_HOST,
    wsPort: Number(import.meta.env.VITE_REVERB_PORT ?? 8080),
    wssPort: Number(import.meta.env.VITE_REVERB_PORT ?? 443),
    forceTLS: (import.meta.env.VITE_REVERB_SCHEME ?? 'http') === 'https',
    enabledTransports: ['ws', 'wss'],
    namespace: false,
});
```

Then subscribe to a conversation's channel. Its name holds the `channel_version` the routes return with the conversation, which [goes up when members change](../guides/live-updates.md#when-members-change):

```ts
import { useEcho } from '@laravel/echo-react';

useEcho(`chat.conversations.${conversationId}.${conversation.channel_version}`, ['MessageSent', 'MessageEdited', 'MessagesRead'], (event) => {
    // event.message, event.by, event.last_read_message_id, ...
});
```

## A small fetch helper

The recipes in these docs call the routes through a helper like this one. It sends the session's CSRF token, and the `X-Socket-ID` header so the tab that made a change doesn't hear its own broadcast (it already has the change from the response):

```ts
import { echo } from '@laravel/echo-react';

const BASE = '/api/chat';

function xsrfToken(): string {
    const match = document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]*)/);
    return match ? decodeURIComponent(match[1]) : '';
}

export async function api<T = unknown>(method: string, path: string, body?: unknown): Promise<T> {
    const headers: Record<string, string> = { Accept: 'application/json', 'X-XSRF-TOKEN': xsrfToken() };
    const socket = echo().socketId();
    if (socket) headers['X-Socket-ID'] = socket;
    const form = body instanceof FormData; // multipart sets its own Content-Type
    if (body !== undefined && !form) headers['Content-Type'] = 'application/json';

    const response = await fetch(BASE + path, {
        method,
        credentials: 'same-origin',
        headers,
        body: body === undefined ? undefined : form ? body : JSON.stringify(body),
    });
    if (!response.ok) {
        const error = await response.json().catch(() => ({}));
        throw new Error(error.message ?? `${method} ${path} failed (${response.status})`);
    }
    return response.status === 204 ? (undefined as T) : ((await response.json()) as T);
}
```

[Live updates](../guides/live-updates.md) covers every channel and event, and the presence channel for typing indicators and who's online.
