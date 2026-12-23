# HTTP routes

A JSON API that acts as the logged-in user. Mount it with your own prefix and authentication:

```rust
.with_routing(|routing, _| {
    routing.api(|route| {
        route.prefix("/chat").middleware(Authenticate::via::<ApiTokens>()).group(|route| {
            musonza_chat::http::routes::<User>(route);
        });
    });
})
```

`ApiTokens` stands for a guard you write that finds the user from a token; [Use it from a mobile app](../getting-started/mobile-apps.md#1-issue-tokens) has one. For a web page, mount the routes in `routing.web(...)` behind `Authenticate`, as in [The JSON API and live updates](../getting-started/api-and-live-updates.md#mount-the-routes).

| Method | Path | Does |
| --- | --- | --- |
| GET | `/conversations?archived=&before=&limit=` | Inbox, pinned conversations first, with unread and unread-mention counts, each conversation's first 10 members and `participant_count`. Pass the last entry's `cursor` as `before` for the next page |
| POST | `/conversations` | Start a group (`participant_ids`, `name`, `public`, `data`) or a direct conversation (`direct: true`, one participant, which may be the user; an existing one comes back with 200) |
| GET | `/conversations/{id}` | Conversation, my membership (`participant`), the first 10 members, `participant_count`, unread count |
| PATCH | `/conversations/{id}` | Rename or replace data (`name`, `data`); admins only in a group |
| GET | `/conversations/{id}/participants?after=&limit=` | Members in the order they joined; pass the last `id` as `after` for the next page |
| POST | `/conversations/{id}/participants` | Add members (`participant_ids`, checked by each kind's resolver); admins only when `CHAT_MEMBER_REMOVAL=admins` |
| DELETE | `/conversations/{id}/participants/{participant}?kind=` | Leave, or remove a member if the removal rule allows |
| PUT | `/conversations/{id}/participants/{participant}/role?kind=` | Admins set `role` to `admin` or `member` |
| GET | `/messages/search?q=&conversation_id=&before=&limit=` | Search messages I can see, newest first, across my conversations or in one |
| GET | `/conversations/{id}/messages?before=&limit=` | Messages newest first, each with reactions, `flagged` (by me), `attachments` (with signed `url`s), `reply_count`, a `reply_to` preview, `pinned` and `mentions`; ones I deleted are left out |
| POST | `/conversations/{id}/messages` | Send (`body`, `type`, `data`, `reply_to_id`, `mentions`: members). Send as `multipart/form-data` with `files[]` to attach files; without a `type`, that makes an `image` message when every file is an image, and a `file` message otherwise |
| GET | `/conversations/{id}/messages/{message}/replies?before=&limit=` | Replies to a message, newest first |
| GET | `/conversations/{id}/messages/{message}/attachments/{attachment}` | The file itself, for members who can see the message (when a signed link has expired) |
| POST | `/conversations/{id}/read` | Mark read |
| POST | `/conversations/{id}/clear` | Clear history for me |
| POST / DELETE | `/conversations/{id}/archive` | Archive / unarchive for me |
| PUT / DELETE | `/conversations/{id}/mute` | Mute for me (optional `minutes`, otherwise until unmuted) / unmute |
| PUT / DELETE | `/conversations/{id}/pin` | Pin to the top of my inbox / unpin |
| GET | `/conversations/{id}/pins?before=&limit=` | Pinned messages, most recently pinned first |
| POST / DELETE | `/conversations/{id}/messages/{message}/pin` | Pin / unpin a message for everyone |
| GET | `/mentions?before=&limit=` | Messages that mention me, newest first, across my conversations |
| POST | `/conversations/{id}/typing` | Tell the others I'm typing (`typing`, default `true`; `false` when I stop) |
| GET | `/conversations/{id}/presence?limit=` | Online status and last seen of up to `limit` members (100 by default), online first |
| GET | `/presence?limit=` | Online status and last seen of up to `limit` people I share a conversation with (100 by default), online first |
| POST / DELETE | `/presence` | Heartbeat: keep me online for `CHAT_ONLINE_SECONDS` / go offline now |
| POST | `/conversations/{id}/messages/{message}/reactions` | React (`reaction`) |
| DELETE | `/conversations/{id}/messages/{message}/reactions/{reaction}` | Remove my reaction |
| PATCH | `/conversations/{id}/messages/{message}` | Edit my message (`body`) |
| POST | `/conversations/{id}/messages/{message}/unsend` | Unsend my message for everyone |
| DELETE | `/conversations/{id}/messages/{message}` | Delete the message for me only |
| POST | `/conversations/{id}/messages/{message}/restore` | Undo a delete for me |
| POST | `/conversations/{id}/messages/{message}/save` | Copy the message, with its files, into my conversation with myself; returns the copy, with `saved_from` and `saved_from_details` |
| POST / DELETE | `/conversations/{id}/messages/{message}/flag` | Flag (optional `reason`, up to 500 characters) / withdraw my flag |

Where a route takes participants (`participant_ids`, `mentions`), each is an id of the logged-in user's kind, as a string or a number, or `{ "kind": "contact", "id": "c_81f2" }` for anyone else. In a path, add `?kind=contact`. Users can add participants of other kinds once you [allow it](../guides/participant-details.md#who-users-may-add).

[`openapi.yaml`](../openapi.yaml) describes every route, its inputs, responses and errors as an OpenAPI 3.1 spec, ready for Swagger UI, Redoc or a client generator. Set its server URL to wherever you mount the routes.

Every route needs a logged-in user, and conversation routes need that user to be a member: anyone else gets a 404, so conversation ids can't be probed. Unlike the PHP routes, clients never say who they are in the request body; the sender is always the logged-in user.

Errors come back as JSON with the status of the matching [`ChatError`](errors.md).
