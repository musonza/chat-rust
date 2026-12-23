# Live updates

Every event except `ConversationStarted`, `MessageFlagged` and `MessageUnflagged` also broadcasts over the app's broadcast connection ([Reverb](https://reverb.laravel.com)), on private channels:

| Channel | Who may subscribe | Events |
| --- | --- | --- |
| `chat.conversations.{id}.{channel_version}` | Members of the conversation | `MessageSent` (with the whole message), `MessageEdited`, `MessageUnsent`, `MessageRemoved`, `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`, `MessagePinned`, `MessageUnpinned`, `ParticipantsJoined`, `ParticipantsLeft`, `ConversationUpdated` (a new name or data), `ParticipantRoleChanged`, `ParticipantTyping`, `PresenceChanged`, and a bot's [streamed reply](bots.md#streaming-replies) |
| `chat.presence.{id}.{channel_version}` (presence) | Members of the conversation | Who has the conversation open, and client events (whispers) |
| `chat.participants.{kind}.{id}`, such as `chat.participants.user.42` (kind and id written with `broadcasting::channel_segment`, so `ada.l@example.com` becomes `ada=2El@example=2Ecom`) | That participant only | `ParticipantsJoined` and `ParticipantsLeft` for conversations they were added to or removed from, so an inbox can pick up a new conversation; `MessageDeletedForParticipant` and `MessageRestoredForParticipant`, so their other devices hide or show the message; `ParticipantsMentioned` when a message mentions them |

`channel_version` is a number on the conversation, in every response that has one: `GET /conversations` (as `conversation.channel_version`), `GET /conversations/{id}` and so on. It goes up when members change. See [When members change](#when-members-change).

Register the authorization handlers with the app's channels, using the same user type as the routes:

```rust
.with_routing(|routing, _| {
    routing.channels(|channel| {
        musonza_chat::broadcasting::channels::<User>(channel);
    });
})
```

That endpoint, `POST /broadcasting/auth`, needs a session. Clients that sign in with a token, such as mobile apps, need [a route behind your token guard](../getting-started/mobile-apps.md#2-mount-the-routes-and-the-channels).

Then set `BROADCAST_CONNECTION=reverb` and the `REVERB_*` variables as in the [broadcasting guide](https://github.com/laravel/rust-framework/blob/0.x/docs/broadcasting.md). Until then broadcasts go to `discard`, the framework's default. Set `CHAT_BROADCAST=false` to keep chat events off a connection the app uses for its own broadcasts.

Live updates don't wait for a queue worker: the request (or job) that makes a change publishes it to Reverb once the change is saved, and messages in a conversation go out in the order they were sent. If Reverb is down, or takes more than two seconds, the change still succeeds, and the update goes to your queue for a worker to try again for a few seconds. With the `sync` queue, which can't try again, the error is reported instead. Either way, clients catch up when they next load the conversation.

If you'd rather have workers publish everything, name a queue for broadcasts with `BROADCAST_QUEUE` or `BROADCAST_QUEUE_CONNECTION`. Give it workers of its own: each update is then a job to store, claim and delete, and in a busy group one worker can fall seconds behind. Several servers or workers can publish two messages in the wrong order, so clients should keep messages sorted by `id`.

In the browser, with Echo configured with `namespace: false`:

```js
useEcho(`chat.conversations.${id}.${channelVersion}`, ['MessageSent', 'MessagesRead', 'MessageReactionAdded', 'MessageReactionRemoved'], (event) => {
    // event.message, event.by, event.last_read_message_id, ...
});
```

## When members change

Reverb checks who may join a channel once, when they subscribe, and can't take one subscription away later. A page (or a client someone wrote themselves) could go on listening after its user was removed. So the conversation moves instead: `channel_version` goes up, everything from then on is broadcast on the new channels, and only its members may join them. Nothing depends on the removed person's client doing the right thing.

It moves when someone leaves, is removed or is anonymized. It also moves when people are added, so a message sent before they joined, but still waiting to be published, doesn't reach them. With [`CHAT_NEW_MEMBERS_SEE_HISTORY`](../reference/configuration.md) on they may read it anyway, so adding people doesn't move the conversation.

The members have to follow. `ParticipantsLeft` or `ParticipantsJoined` is the last event on the old channel, and carries the new `channel_version`. When it differs from the one you have:

1. Leave the old channels, and stop there if `ParticipantsLeft` names your own user.
2. Subscribe to the ones with the new `channel_version`.
3. Once subscribed, load the conversation and its newest messages again, for what was sent in between.

These two events also reach the tab that made the change, which other events leave out. Someone who was offline misses them: their next subscription is refused with a 403, so load the conversation again when that happens, and use the `channel_version` it has now.

```js
useEffect(() => {
    const name = `chat.conversations.${id}.${channelVersion}`;
    const follow = (event) => setChannelVersion(event.channel_version);
    echo()
        .private(name)
        .subscribed(loadConversationAndMessages) // sets channelVersion, among others
        .error(loadConversation)
        .listen('ParticipantsLeft', follow)
        .listen('ParticipantsJoined', follow);
    return () => echo().leaveChannel(`private-${name}`);
}, [id, channelVersion]);
```

Anonymizing someone moves every conversation they are in, direct ones too. The others hear `ParticipantsLeft` with an empty `participants`, and follow in the same way.

A broadcast that waited in a queue still goes to the channels from when its message was sent. So someone who was removed can get a message from before that late, but none from after.

In a group with thousands of people online, each change makes every one of them subscribe again. Adding or removing many people in one call moves the conversation once. A direct conversation only moves when one of its two members is anonymized.

## Typing and online status

The package answers three questions, each its own way:

- **Who is typing?** `conversation.typing(&me, true)` (`POST /conversations/{id}/typing`) publishes `ParticipantTyping { conversation_id, participant, typing }` on the conversation's channel straight away, leaving out the sender's tab. The server checks membership and fills in `participant` from the logged-in user, so nobody can type as someone else, and inboxes, which listen on every conversation's channel, can show "typing…" in the list too. Nothing is stored.
- **Who is online?** Each open app sends a heartbeat, `presence::heartbeat(&me)` (`POST /presence`), about every half `CHAT_ONLINE_SECONDS` (60 by default). Someone counts as online until that long after their latest one, or until `presence::go_offline` (`DELETE /presence`) when they close the app or sign out. Coming online and going offline publish `PresenceChanged { participant, online, last_seen_at, online_until }` on the channel of every conversation they are in. A tab that dies without a word just stops sending heartbeats, so clients show someone as offline once `online_until` passes. Someone with two tabs open who closes one shows as offline until the other's next heartbeat.
- **When was someone last seen?** `presence::presence_of(&me, people)` and `presence::contacts_presence(&me, 100)` (`GET /presence`, `GET /conversations/{id}/presence`) return a `PresenceStatus` with `online` and `last_seen_at`. Only people who share a conversation with the viewer are included, so strangers' habits stay private.

```js
// While the app is open.
const beat = () => axios.post('/api/chat/presence');
beat();
const timer = setInterval(beat, 25_000);
addEventListener('pagehide', () => fetch('/api/chat/presence', { method: 'DELETE', keepalive: true }));

// At most every few seconds while the user types, and once with false when they stop or send.
axios.post(`/api/chat/conversations/${id}/typing`, { typing: true });

useEcho(`chat.conversations.${id}.${channelVersion}`, ['ParticipantTyping', 'PresenceChanged'], (event) => {
    // event.participant, event.typing; or event.online, event.last_seen_at, event.online_until
});
```

Bots don't send heartbeats or typing events; their `BotReplyStarted` serves as their typing indicator.

Each conversation also has a presence channel, `chat.presence.{id}.{channel_version}`, that only members may join, for "who has this conversation open right now". Reverb tells everyone on it who else is there. Each member appears as `{ kind, id, details }`, with `details` from your [participant details](participant-details.md) hook, under the id `kind:id` (such as `user:42`):

```js
const { channel } = useEchoPresence(`chat.presence.${id}.${channelVersion}`);

useEffect(() => {
    channel()
        ?.here((members) => setHere(members))
        .joining((member) => setHere((all) => [...all, member]))
        .leaving((member) => setHere((all) => all.filter((m) => m.id !== member.id)));
}, [channel]);
```

Members on it can also whisper to each other without a round trip to your app, such as a cheaper typing indicator for very large groups. Whispers come from the browser, so treat them as hints: trust the sender's id from the presence member list, not from the whisper.

Requests to the HTTP routes that carry an `X-Socket-ID` header leave that browser tab out of the broadcast, since it already has the change from the response. A malformed header is refused with a 400 before anything changes.

`MessageEdited` says which message changed, not what it says now, because members who joined after that message may not see it. Load it with `GET /conversations/{id}/messages?before={message id + 1}&limit=1`, if it is on screen, and check the `id` of what comes back.

Reverb refuses requests over 10,000 bytes, so a `MessageSent` or `BotReplyEnded` for a longer message (about 9,000 characters, fewer with many quotes, line breaks or emoji) goes out shortened: `truncated: true` in the event, the first 1,000 characters in `message.body`, `null` in `message.data`, and an empty `attachments` if they don't fit either. Load the whole message with `GET /conversations/{id}/messages?before={message id + 1}&limit=1`. A `ConversationUpdated` with too much `data` leaves it out and says `truncated` too. When too many people join, leave or are mentioned at once for one event, several go out, each with some of them. If your server accepts more (`REVERB_MAX_REQUEST_SIZE`), raise `CHAT_BROADCAST_MAX_BYTES` with it.

One server process publishes a conversation's messages in the order of their ids. With several processes, or when Reverb was down and an event went out later from the queue, messages can arrive in another order. Keep them sorted by `id`, rather than adding each new one at the end.

A `MessagesRead` receipt goes out when someone's read position moves (`POST /read`); sending a message moves the sender's read position without a separate receipt.

For a worked example, see the [typing and who's online](../recipes/typing-and-presence.md) recipe.
