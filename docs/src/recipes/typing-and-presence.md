# Typing indicators and who's online

**Goal:** a green dot and "Last seen 5 min ago" next to people, "Alice is typing…" in the conversation and in the inbox list, and "Bob here now" for who has a conversation open.

**Uses:** heartbeats (`POST`/`DELETE /presence`), `GET /presence`, `POST /conversations/{id}/typing`, the `PresenceChanged` and `ParticipantTyping` events on each conversation's channel, and the presence channel `chat.presence.{id}.{channel_version}`. The [demo app](../getting-started/demo.md) does all of this in `resources/js/lib/presence.ts`.

## What the server does

Mount the [routes](../reference/http-routes.md) and [authorize the channels](../getting-started/api-and-live-updates.md#authorize-the-channels); there is nothing else to set up. The package:

- keeps a last-seen time per person in `chat_presences`, and counts them online for `CHAT_ONLINE_SECONDS` (60 by default) after each heartbeat;
- publishes `PresenceChanged { participant, online, last_seen_at, online_until }` on every conversation channel of someone who comes online or goes offline;
- publishes `ParticipantTyping { conversation_id, participant, typing }` on the conversation's channel when a member says they are typing, after checking they are a member;
- only tells people the status of those they share a conversation with.

Both events skip the queue, so they arrive at once even when a queue worker is busy with bot replies.

## The hook

One hook, used by the inbox page, follows every conversation it lists. It takes the names of their channels, which hold the `channel_version` that [goes up when members change](../guides/live-updates.md#when-members-change); the [live inbox](live-inbox.md) recipe keeps those current:

```tsx
import { echo } from '@laravel/echo-react';
import { useCallback, useEffect, useRef, useState } from 'react';

type Ref = { kind: string; id: string };
type PresenceStatus = { participant: Ref; online: boolean; last_seen_at: string | null; online_until: string | null };
const key = (r: Ref) => `${r.kind}:${r.id}`;

const HEARTBEAT_MS = 25_000; // under half of CHAT_ONLINE_SECONDS
const TYPING_TTL_MS = 6_000; // forget typists who stopped without saying so

export function usePresenceAndTyping(me: Ref, channelNames: string[]) {
    const [presence, setPresence] = useState<Record<string, PresenceStatus>>({});
    const [typing, setTyping] = useState<Record<number, Record<string, number>>>({});
    const [now, setNow] = useState(Date.now());
    const names = channelNames.join(' ');

    // Stay online while the tab is visible; go offline when it closes.
    useEffect(() => {
        const beat = () => document.visibilityState === 'visible' && api('POST', '/presence');
        const leave = () => fetch('/api/chat/presence', { method: 'DELETE', keepalive: true, credentials: 'same-origin', headers: csrfHeaders() });
        beat();
        const timer = setInterval(beat, HEARTBEAT_MS);
        document.addEventListener('visibilitychange', beat);
        window.addEventListener('pagehide', leave);
        return () => {
            clearInterval(timer);
            document.removeEventListener('visibilitychange', beat);
            window.removeEventListener('pagehide', leave);
        };
    }, []);

    // The people I share a conversation with, online ones first (up to 100; `?limit=` goes to 500).
    useEffect(() => {
        api<PresenceStatus[]>('GET', '/presence').then((list) =>
            setPresence(Object.fromEntries(list.map((s) => [key(s.participant), s]))),
        );
    }, [names]);

    useEffect(() => {
        const channels = channelNames.map((name) => echo().private(name));
        const onPresence = (e: PresenceStatus) => setPresence((all) => ({ ...all, [key(e.participant)]: e }));
        const onTyping = (e: { conversation_id: number; participant: Ref; typing: boolean }) => {
            if (key(e.participant) === key(me)) return;
            setTyping((all) => {
                const { [key(e.participant)]: _, ...rest } = all[e.conversation_id] ?? {};
                return { ...all, [e.conversation_id]: e.typing ? { ...rest, [key(e.participant)]: Date.now() } : rest };
            });
        };
        // A message ends its sender's typing.
        const onMessage = (e: { conversation_id: number; sender: Ref }) =>
            setTyping((all) => {
                const { [key(e.sender)]: _, ...rest } = all[e.conversation_id] ?? {};
                return { ...all, [e.conversation_id]: rest };
            });
        channels.forEach((c) => c.listen('PresenceChanged', onPresence).listen('ParticipantTyping', onTyping).listen('MessageSent', onMessage));
        return () =>
            channels.forEach((c) =>
                c.stopListening('PresenceChanged', onPresence).stopListening('ParticipantTyping', onTyping).stopListening('MessageSent', onMessage),
            );
    }, [names]);

    // A clock: drops quiet typists, and flips people offline when online_until passes.
    useEffect(() => {
        const timer = setInterval(() => {
            const at = Date.now();
            setNow(at);
            setTyping((all) =>
                Object.fromEntries(
                    Object.entries(all).map(([id, t]) => [id, Object.fromEntries(Object.entries(t).filter(([, seen]) => at - seen < TYPING_TTL_MS))]),
                ),
            );
        }, 1000);
        return () => clearInterval(timer);
    }, []);

    const isOnline = (who: Ref) => {
        const s = presence[key(who)];
        return Boolean(s?.online && s.online_until && Date.parse(s.online_until) > now);
    };
    const typistsIn = useCallback((conversationId: number) => Object.keys(typing[conversationId] ?? {}), [typing]);

    return { presence, isOnline, typistsIn, now };
}

/** Call with true on each keystroke, and false after sending or clearing the draft. */
export function useTypingSender(conversationId: number) {
    const last = useRef(0);
    return (isTyping: boolean) => {
        const at = Date.now();
        if (isTyping && at - last.current < 2500) return; // at most one request per 2.5 s
        if (!isTyping && last.current === 0) return;
        last.current = isTyping ? at : 0;
        api('POST', `/conversations/${conversationId}/typing`, { typing: isTyping });
    };
}
```

`api` is the helper from [The JSON API and live updates](../getting-started/api-and-live-updates.md#a-small-fetch-helper), and `csrfHeaders` stands for a function that returns its CSRF header.

In the inbox:

```tsx
const { presence, isOnline, typistsIn, now } = usePresenceAndTyping(
    me,
    inbox.map((e) => `chat.conversations.${e.conversation.id}.${e.conversation.channel_version}`),
);

<Avatar person={other} online={isOnline(other)} />
<span>{typistsIn(entry.conversation.id).length > 0 ? 'typing…' : lastSeen(presence[key(other)], now)}</span>
```

where `lastSeen` turns `last_seen_at` into "Last seen 5 min ago" (the demo's version also says "today at" and "yesterday at").

## Who has this conversation open

That is the presence channel's job. Join it in the conversation view; each member on it appears as `{ kind, id, details }` with `details` from your [participant details](../guides/participant-details.md) hook:

```tsx
useEffect(() => {
    const name = `chat.presence.${conversationId}.${channelVersion}`;
    echo()
        .join(name)
        .here((members) => setHere(members))
        .joining((m) => setHere((all) => [...all, m]))
        .leaving((m) => setHere((all) => all.filter((x) => key(x) !== key(m))));
    return () => echo().leaveChannel(`presence-${name}`);
}, [conversationId, channelVersion]);
```

## Notes

- Typing goes through your app, so the server vouches for who is typing. For very large groups where that is too many requests, members on the presence channel can whisper to each other instead; treat whispers as hints and trust the sender's id from the member list, not from the whisper.
- Bots don't send heartbeats or typing events. A bot's `BotReplyStarted` event is its typing indicator; see [Bots](../guides/bots.md#streaming-replies).
- Someone with two tabs open who closes one shows as offline until the other's next heartbeat.
- In Rust, the same calls are `presence::heartbeat`, `presence::go_offline`, `presence::presence_of`, `presence::contacts_presence` and `conversation.typing(&who, true)`.
