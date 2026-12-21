# Live updates

Every event except `ConversationStarted`, `MessageFlagged` and `MessageUnflagged` also broadcasts over the app's broadcast connection ([Reverb](https://reverb.laravel.com)), on private channels:

| Channel | Who may subscribe | Events |
| --- | --- | --- |
| `chat.conversations.{id}` | Members of the conversation | `MessageSent` and `MessageEdited` (with the whole message), `MessageUnsent`, `MessagesRead`, `MessageReactionAdded`, `MessageReactionRemoved`, `MessagePinned`, `MessageUnpinned`, `ParticipantsJoined`, `ParticipantsLeft`, `ConversationUpdated` (a new name or data), `ParticipantRoleChanged`, and a bot's [streamed reply](bots.md#streaming-replies) |
| `chat.presence.{id}` (presence) | Members of the conversation | Who has the conversation open, and typing indicators as client events |
| `chat.participants.{kind}.{id}`, such as `chat.participants.user.42` | That participant only | `ParticipantsJoined` and `ParticipantsLeft` for conversations they were added to or removed from, so an inbox can pick up a new conversation; `MessageDeletedForParticipant` and `MessageRestoredForParticipant`, so their other devices hide or show the message; `ParticipantsMentioned` when a message mentions them |

Register the authorization handlers with the app's channels, using the same user type as the routes:

```rust
.with_routing(|routing, _| {
    routing.channels(|channel| {
        musonza_chat::broadcasting::channels::<User>(channel);
    });
})
```

Then set `BROADCAST_CONNECTION=reverb` and the `REVERB_*` variables as in the [broadcasting guide](https://github.com/laravel/rust-framework/blob/0.x/docs/broadcasting.md). Until then broadcasts go to `discard`, the framework's default. Set `CHAT_BROADCAST=false` to keep chat events off a connection the app uses for its own broadcasts.

A queue worker delivers broadcasts by default. With `BROADCAST_QUEUE_CONNECTION=sync` they are published by the request that causes them. If that fails (say Reverb is down), the error is reported and the change still succeeds; clients catch up when they next load the conversation.

In the browser, with Echo configured with `namespace: false`:

```js
useEcho(`chat.conversations.${id}`, ['MessageSent', 'MessagesRead', 'MessageReactionAdded', 'MessageReactionRemoved'], (event) => {
    // event.message, event.by, event.last_read_message_id, ...
});
```

## Typing and online status

Each conversation also has a presence channel, `chat.presence.{id}`, that only members may join. Reverb tells everyone on it who else is there, and members whisper typing indicators to each other without a round trip to your app. Each member appears as `{ kind, id, details }`, with `details` from your [participant details](participant-details.md) hook, under the id `kind:id` (such as `user:42`):

```js
const { channel } = useEchoPresence(`chat.presence.${id}`);

useEffect(() => {
    channel()
        ?.here((members) => setOnline(members))
        .joining((member) => setOnline((all) => [...all, member]))
        .leaving((member) => setOnline((all) => all.filter((m) => m.id !== member.id)))
        .listenForWhisper('typing', ({ id, typing }) => setTyping(id, typing));
}, [channel]);

// In the composer, at most every few seconds while the user types:
channel()?.whisper('typing', { id: `user:${me.id}`, typing: true });
```

Whispers come from the browser, so treat them as hints: trust the sender's id from the presence member list, not from the whisper. Bots don't whisper; their `BotReplyStarted` serves as their typing indicator.

Requests to the HTTP routes that carry an `X-Socket-ID` header leave that browser tab out of the broadcast, since it already has the change from the response. A malformed header is refused with a 400 before anything changes.

A `MessagesRead` receipt goes out when someone's read position moves (`POST /read`); sending a message moves the sender's read position without a separate receipt. Members who are removed stay subscribed until their page leaves the channel, so clients should leave `chat.conversations.{id}` when a `ParticipantsLeft` names their own user. A participant whose `kind` has characters a channel name can't hold (anything other than ASCII letters, digits, `_` and `-`) gets no personal channel.
