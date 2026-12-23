# A live inbox with unread counts

**Goal:** a sidebar of conversations that stays current without reloading: new messages bump a conversation to the top and add to its unread badge, conversations someone adds you to appear on their own, and the tab title shows the total.

**Uses:** `GET /conversations`, the conversation channels, and your own participant channel.

## The server side

Nothing to write: the [mounted routes](../getting-started/api-and-live-updates.md) already serve the inbox. `GET /conversations` returns entries like this, pinned conversations first, then by latest activity:

```json
{
  "conversation": { "id": 7, "name": "Launch team", "last_message_id": 120, "last_message_at": "...", "channel_version": 0 },
  "participant": { "last_read_message_id": 118, "muted_at": null, "pinned_at": null },
  "unread_count": 2,
  "unread_mention_count": 1,
  "participants": [{ "messageable_type": "user", "messageable_id": "1", "details": { "name": "Alice" } }],
  "participant_count": 3,
  "cursor": "0.1766361600000000.7"
}
```

`?archived=true` lists archived conversations instead, and `?limit=` sets how many to list (25 by default, at most 100). For the next page, pass the last entry's `cursor` as `?before=`. `participants` holds the first 10 members, and `participant_count` says how many there are. If you render the first paint on the server (with Inertia, say), call `musonza_chat::inbox(&user, InboxOptions::default())` in your handler and pass the entries as a prop.

## The client

Two kinds of channel keep it current:

- **Your own channel**, `chat.participants.user.{id}`, hears `ParticipantsJoined` and `ParticipantsLeft` when someone adds you to or removes you from a conversation, and `ParticipantsMentioned` when you're mentioned. Reload the inbox on the first two.
- **Each conversation's channel**, `chat.conversations.{id}.{channel_version}`, hears `MessageSent`. Move that conversation up and count it as unread, unless it's the one open on screen or you sent it. It also hears `ParticipantsLeft` and `ParticipantsJoined`, after which the conversation [goes on with a new `channel_version`](../guides/live-updates.md#when-members-change): reload the inbox to get it, and once more when the new channel is joined, for what was sent in between.

```tsx
import { echo } from '@laravel/echo-react';
import { useCallback, useEffect, useRef, useState } from 'react';
import { api } from './api'; // the helper from "The JSON API and live updates"

type Ref = { kind: string; id: string };

interface InboxEntry {
    conversation: { id: number; name: string | null; last_message_id: number | null; channel_version: number };
    participant: { pinned_at: string | null };
    unread_count: number;
    unread_mention_count: number;
}

export function useInbox(me: Ref, openId: number | null) {
    const [inbox, setInbox] = useState<InboxEntry[]>([]);
    const openRef = useRef(openId);
    openRef.current = openId;

    const load = useCallback(() => api<InboxEntry[]>('GET', '/conversations').then(setInbox), []);
    useEffect(() => void load(), [load]);

    // Added to or removed from a conversation: reload the list.
    useEffect(() => {
        const channel = echo().private(`chat.participants.${me.kind}.${me.id}`);
        channel.listen('ParticipantsJoined', load).listen('ParticipantsLeft', load);
        return () => void channel.stopListening('ParticipantsJoined', load).stopListening('ParticipantsLeft', load);
    }, [me.kind, me.id, load]);

    // A message anywhere: bump it below the pinned ones, and count it.
    const names = inbox.map((e) => `chat.conversations.${e.conversation.id}.${e.conversation.channel_version}`).join(' ');
    const moving = useRef(new Set<number>());
    useEffect(() => {
        if (!names) return;
        let current = true;
        const channels = names.split(' ').map((name) => {
            const channel = echo().private(name);
            // It moved here: load what was sent before we joined.
            if (moving.current.delete(Number(name.split('.')[2]))) channel.subscribed(load);
            // Refused: it moved while we were offline.
            return channel.error(() => current && load());
        });
        // Someone left or joined, so the conversation may go on in a new channel.
        const onMembers = (e: { conversation_id: number; channel_version: number }) => {
            const before = names.split(' ').find((name) => name.startsWith(`chat.conversations.${e.conversation_id}.`));
            if (before && before !== `chat.conversations.${e.conversation_id}.${e.channel_version}`) {
                echo().leaveChannel(`private-${before}`);
                moving.current.add(e.conversation_id);
            }
            void load();
        };
        const onMessage = (e: { conversation_id: number; message_id: number; sender: Ref }) => {
            const mine = e.sender.kind === me.kind && e.sender.id === me.id;
            const counts = !mine && openRef.current !== e.conversation_id;
            setInbox((entries) => {
                const entry = entries.find((x) => x.conversation.id === e.conversation_id);
                if (!entry) return entries;
                const bumped = {
                    ...entry,
                    conversation: { ...entry.conversation, last_message_id: e.message_id },
                    unread_count: entry.unread_count + (counts ? 1 : 0),
                };
                const rest = entries.filter((x) => x !== entry);
                const pinned = rest.filter((x) => x.participant.pinned_at);
                const others = rest.filter((x) => !x.participant.pinned_at);
                return entry.participant.pinned_at
                    ? [bumped, ...pinned, ...others]
                    : [...pinned, bumped, ...others];
            });
        };
        channels.forEach((c) =>
            c.listen('MessageSent', onMessage).listen('ParticipantsLeft', onMembers).listen('ParticipantsJoined', onMembers),
        );
        return () => {
            current = false;
            channels.forEach((c) =>
                c
                    .stopListening('MessageSent', onMessage)
                    .stopListening('ParticipantsLeft', onMembers)
                    .stopListening('ParticipantsJoined', onMembers),
            );
        };
    }, [names, me.kind, me.id, load]);

    // Opening a conversation reads it.
    const open = useCallback(async (id: number) => {
        await api('POST', `/conversations/${id}/read`);
        setInbox((entries) =>
            entries.map((e) => (e.conversation.id === id ? { ...e, unread_count: 0, unread_mention_count: 0 } : e)),
        );
    }, []);

    const total = inbox.reduce((sum, e) => sum + e.unread_count, 0);
    useEffect(() => {
        document.title = total > 0 ? `(${total}) Chat` : 'Chat';
    }, [total]);

    return { inbox, open, reload: load };
}
```

## Notes

- Subscribing to every conversation in the inbox is fine for tens of conversations. For hundreds, subscribe to the ones on screen and reload the list when the window regains focus.
- The server counts unread from each member's read position, so a reload is always correct; the client-side counting is only there to avoid one.
- Counts from the server stop at 100 in each conversation. Show them as "99+", as in `count > 99 ? '99+' : count`.
- For a badge outside the chat screen (in your app's navigation, say), `musonza_chat::total_unread(&user)` gives the total.
- The demo's [`Chat.tsx`](https://github.com/musonza/chat-rust/blob/main/examples/demo/resources/js/pages/Chat.tsx) does all this, plus the mentions feed and search.
