# Typing indicators and who's online

**Goal:** show which members have the conversation open right now, and "Alice is typing…" while someone writes, without a request to your app for every keystroke.

**Uses:** the presence channel `chat.presence.{id}` and client events (whispers).

## What the server does

Nothing beyond [authorizing the channels](../getting-started/api-and-live-updates.md#authorize-the-channels). `musonza_chat::broadcasting::channels::<User>` registers `chat.presence.{id}`, which only members may join. Each member on it appears as:

```json
{ "kind": "user", "id": 42, "details": { "name": "Alice Moyo" } }
```

with `details` from your [participant details](../guides/participant-details.md) hook. Typing indicators are whispers: browser-to-browser messages that Reverb relays to the others on the channel, never touching your app.

## The hook

```tsx
import { echo } from '@laravel/echo-react';
import { useEffect, useRef, useState } from 'react';

type Member = { kind: string; id: number; details: { name: string } | null };
const key = (m: { kind: string; id: number }) => `${m.kind}:${m.id}`;

const QUIET_AFTER_MS = 5000; // forget typists who stopped without saying so
const WHISPER_EVERY_MS = 2500; // at most one "typing" whisper per 2.5 s

export function usePresence(conversationId: number, me: { kind: string; id: number }) {
    const [online, setOnline] = useState<Record<string, Member>>({});
    const [typing, setTyping] = useState<Record<string, number>>({}); // key -> last whisper time
    const lastWhisper = useRef(0);
    const name = `chat.presence.${conversationId}`;

    useEffect(() => {
        echo()
            .join(name)
            .here((members: Member[]) => setOnline(Object.fromEntries(members.map((m) => [key(m), m]))))
            .joining((m: Member) => setOnline((all) => ({ ...all, [key(m)]: m })))
            .leaving((m: Member) =>
                setOnline((all) => {
                    const { [key(m)]: _, ...rest } = all;
                    return rest;
                }),
            )
            .listenForWhisper('typing', (e: { id: string; typing: boolean }) =>
                setTyping((t) => {
                    const { [e.id]: _, ...rest } = t;
                    return e.typing ? { ...rest, [e.id]: Date.now() } : rest;
                }),
            );
        return () => echo().leaveChannel(`presence-${name}`);
    }, [name]);

    useEffect(() => {
        const timer = setInterval(() => {
            const now = Date.now();
            setTyping((t) => {
                const fresh = Object.fromEntries(Object.entries(t).filter(([, at]) => now - at < QUIET_AFTER_MS));
                return Object.keys(fresh).length === Object.keys(t).length ? t : fresh;
            });
        }, 1000);
        return () => clearInterval(timer);
    }, []);

    /** Call with true on each keystroke, and false after sending or clearing the draft. */
    const setMeTyping = (isTyping: boolean) => {
        const now = Date.now();
        if (isTyping && now - lastWhisper.current < WHISPER_EVERY_MS) return;
        lastWhisper.current = isTyping ? now : 0;
        echo().join(name).whisper('typing', { id: key(me), typing: isTyping });
    };

    const others = (k: string) => k !== key(me);
    return {
        online: Object.values(online).filter((m) => others(key(m))),
        typing: Object.keys(typing)
            .filter(others)
            .map((k) => online[k]?.details?.name ?? 'Someone'),
        setMeTyping,
    };
}
```

In the conversation view:

```tsx
const { online, typing, setMeTyping } = usePresence(conversation.id, me);

<header>{online.length > 0 && `${online.map((m) => m.details?.name).join(', ')} here now`}</header>

<input
    value={draft}
    onChange={(e) => {
        setDraft(e.target.value);
        if (e.target.value) setMeTyping(true);
    }}
/>
{typing.length > 0 && <p>{typing.join(', ')} {typing.length === 1 ? 'is' : 'are'} typing…</p>}
```

When a `MessageSent` arrives, drop its sender from `typing` straight away rather than waiting for the timeout.

## Notes

- Whispers come from browsers, so treat them as hints. Show the name from the presence member list (which your server vouched for), not anything inside the whisper.
- Bots don't whisper. A bot's `BotReplyStarted` event is its typing indicator; see [Bots](../guides/bots.md#streaming-replies).
- Presence is per conversation. For a green dot in the inbox, join the presence channels of the conversations on screen, or keep a separate app-wide presence channel of your own.
