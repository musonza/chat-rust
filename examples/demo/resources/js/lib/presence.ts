import { echo } from '@laravel/echo-react';
import { useCallback, useEffect, useRef, useState } from 'react';

import { api, chat, key, type Ref, xsrfToken } from './api';

/** What the package says about someone's online status. */
export interface PresenceStatus {
    participant: Ref;
    online: boolean;
    last_seen_at: string | null;
    online_until: string | null;
}

/** Who is typing in each conversation: conversation id → participant key → when we last heard. */
export type TypingMap = Record<number, Record<string, number>>;

const HEARTBEAT_MS = 25_000;
/** Typing indicators we haven't heard about for this long are dropped. */
const TYPING_TTL_MS = 6_000;

/** Whether someone counts as online at `now`, going by `online_until`. */
export function isOnline(status: PresenceStatus | undefined, now: number) {
    return Boolean(status?.online && status.online_until && Date.parse(status.online_until) > now);
}

/** "Online", "Last seen 5 min ago", "Last seen yesterday at 9:14 PM", or null if never seen. */
export function lastSeen(status: PresenceStatus | undefined, now: number): string | null {
    if (isOnline(status, now)) return 'Online';
    if (!status?.last_seen_at) return null;
    const at = new Date(status.last_seen_at);
    const minutes = Math.floor((now - at.getTime()) / 60_000);
    if (minutes < 1) return 'Last seen just now';
    if (minutes < 60) return `Last seen ${minutes} min ago`;
    const time = at.toLocaleTimeString([], {
        hour: 'numeric',
        minute: '2-digit',
    });
    const today = new Date(now);
    if (at.toDateString() === today.toDateString()) return `Last seen today at ${time}`;
    const yesterday = new Date(now - 86_400_000);
    if (at.toDateString() === yesterday.toDateString()) return `Last seen yesterday at ${time}`;
    return `Last seen ${at.toLocaleDateString([], { month: 'short', day: 'numeric' })}`;
}

/**
 * Keeps me online while the page is open, and follows who else is online
 * and who is typing on each of `channelNames`, the conversations' channels,
 * from the package's `PresenceChanged` and `ParticipantTyping` broadcasts.
 */
export function usePresenceAndTyping(me: Ref, channelNames: string[]) {
    const [presence, setPresence] = useState<Record<string, PresenceStatus>>({});
    const [presenceLoaded, setPresenceLoaded] = useState(false);
    const [typing, setTyping] = useState<TypingMap>({});
    const [now, setNow] = useState(() => Date.now());
    const names = channelNames.join(' ');

    // Heartbeats while the tab is visible; offline when it closes.
    useEffect(() => {
        const beat = () => {
            if (document.visibilityState === 'visible') void api('POST', chat('/presence')).catch(() => {});
        };
        const leave = () =>
            void fetch(chat('/presence'), {
                method: 'DELETE',
                keepalive: true,
                credentials: 'same-origin',
                headers: {
                    Accept: 'application/json',
                    'X-XSRF-TOKEN': xsrfToken(),
                },
            }).catch(() => {});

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

    // Everyone I share a conversation with, again when the list changes.
    useEffect(() => {
        void api<PresenceStatus[]>('GET', chat('/presence?limit=500')).then((list) => {
            setPresence(Object.fromEntries(list.map((status) => [key(status.participant), status])));
            setPresenceLoaded(true);
        });
    }, [names]);

    useEffect(() => {
        const channels = names ? names.split(' ').map((name) => echo().private(name)) : [];
        const meKey = key(me);

        const onPresence = (event: PresenceStatus) =>
            setPresence((all) => ({ ...all, [key(event.participant)]: event }));
        const onTyping = (event: { conversation_id: number; participant: Ref; typing: boolean }) => {
            const who = key(event.participant);
            if (who === meKey) return;
            setTyping((all) => {
                const { [who]: _, ...rest } = all[event.conversation_id] ?? {};
                return {
                    ...all,
                    [event.conversation_id]: event.typing ? { ...rest, [who]: Date.now() } : rest,
                };
            });
        };
        // A message ends its sender's typing.
        const onMessage = (event: { conversation_id: number; sender: Ref }) =>
            setTyping((all) => {
                const { [key(event.sender)]: _, ...rest } = all[event.conversation_id] ?? {};
                return { ...all, [event.conversation_id]: rest };
            });

        channels.forEach((channel) =>
            channel
                .listen('PresenceChanged', onPresence)
                .listen('ParticipantTyping', onTyping)
                .listen('MessageSent', onMessage),
        );
        return () =>
            channels.forEach((channel) =>
                channel
                    .stopListening('PresenceChanged', onPresence)
                    .stopListening('ParticipantTyping', onTyping)
                    .stopListening('MessageSent', onMessage),
            );
    }, [names, me]);

    // A clock for "last seen" and for dropping heartbeats and typists that went quiet.
    useEffect(() => {
        const timer = setInterval(() => {
            const at = Date.now();
            setNow(at);
            setTyping((all) => {
                let changed = false;
                const fresh: TypingMap = {};
                for (const [conversation, typists] of Object.entries(all)) {
                    const kept = Object.fromEntries(Object.entries(typists).filter(([, t]) => at - t < TYPING_TTL_MS));
                    if (Object.keys(kept).length !== Object.keys(typists).length) changed = true;
                    fresh[Number(conversation)] = kept;
                }
                return changed ? fresh : all;
            });
        }, 1000);
        return () => clearInterval(timer);
    }, []);

    const typistsIn = useCallback((conversationId: number) => Object.keys(typing[conversationId] ?? {}), [typing]);

    return { presence, presenceLoaded, typistsIn, now };
}

/**
 * Tells a conversation I'm typing: at most every few seconds while I type,
 * and once when I stop.
 */
export function useTypingSender(conversationId: number) {
    const last = useRef(0);

    return useCallback(
        (typing: boolean) => {
            const now = Date.now();
            if (typing && now - last.current < 2500) return;
            if (!typing && last.current === 0) return;
            last.current = typing ? now : 0;
            void api('POST', chat(`/conversations/${conversationId}/typing`), {
                typing,
            }).catch(() => {});
        },
        [conversationId],
    );
}
