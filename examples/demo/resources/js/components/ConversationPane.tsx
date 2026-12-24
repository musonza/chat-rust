import { usePage } from '@inertiajs/react';
import { echo } from '@laravel/echo-react';
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';

import {
    api,
    chat,
    conversationChannel,
    type Conversation,
    type DemoUpload,
    type Details,
    isMuted,
    isNotesToSelf,
    key,
    type Message,
    type Participant,
    participantKey,
    type Reaction,
    type Ref,
    senderKey,
    title,
    withMembers,
} from '../lib/api';
import { isOnline, lastSeen, type PresenceStatus, useTypingSender } from '../lib/presence';
import { isTouch, panelCovers } from '../lib/screen';
import ActionSheet, { type SheetAction } from './ActionSheet';
import Avatar from './Avatar';
import Composer, { type ComposerHandle, type Mentionable } from './Composer';
import GroupSettings from './GroupSettings';
import MessageItem, { type MessageActions, type SavedLabel } from './MessageItem';
import PinsPanel from './PinsPanel';
import ThreadPanel from './ThreadPanel';

interface Stream {
    id: string;
    bot: Ref;
    text: string;
    status: string | null;
}

/** What the package's presence channel says about each member. */
interface PresenceMember {
    kind: string;
    id: string;
    details: Details | null;
}

type Panel = { kind: 'thread'; rootId: number } | { kind: 'pins' } | { kind: 'settings' } | null;

const PAGE = 30;

const MUTE_CHOICES: { label: string; minutes: number | null }[] = [
    { label: 'Mute for 1 hour', minutes: 60 },
    { label: 'Mute for 8 hours', minutes: 480 },
    { label: 'Mute until I turn it back on', minutes: null },
];

interface Props {
    id: number;
    me: Ref & { name: string };
    people: (Ref & { name: string })[];
    /** A message to scroll to and highlight, from search, mentions or a pin. */
    focus: { messageId: number; nonce: number } | null;
    /** On a phone: show the inbox again. */
    onBack: () => void;
    onLeft: () => void;
    /** Mute, pin or name changed: the inbox should refresh. */
    onChanged: () => void;
    /** Show another conversation, at a message. */
    onOpen: (conversationId: number, messageId: number) => void;
    /** The name of a conversation in the inbox. */
    placeOf: (conversationId: number) => string | undefined;
    /** Online status and last seen, by participant key. */
    presence: Record<string, PresenceStatus>;
    /** Until then, someone missing from `presence` may still be online. */
    presenceLoaded: boolean;
    /** Who answers when the other person isn't there. */
    bot: { name: string };
    onMessageBot: () => Promise<void>;
    /** Keys of the members typing here now. */
    typists: string[];
    /** The clock that "last seen" and online status are judged by. */
    now: number;
}

export default function ConversationPane({
    id,
    me,
    people,
    focus,
    onBack,
    onLeft,
    onChanged,
    onOpen,
    placeOf,
    presence,
    presenceLoaded,
    bot,
    onMessageBot,
    typists,
    now,
}: Props) {
    const [conversation, setConversation] = useState<Conversation | null>(null);
    const [messages, setMessages] = useState<Message[]>([]);
    const [hasOlder, setHasOlder] = useState(false);
    const [pins, setPins] = useState<Message[]>([]);
    const [streams, setStreams] = useState<Record<string, Stream>>({});
    const [here, setHere] = useState<Record<string, PresenceMember>>({});
    const [panel, setPanel] = useState<Panel>(null);
    const [highlight, setHighlight] = useState<number | null>(null);
    const [muteMenu, setMuteMenu] = useState(false);
    const [menu, setMenu] = useState(false);
    const [dragging, setDragging] = useState(false);
    const [error, setError] = useState<string | null>(null);
    /** The copy of the message just saved to my notes. */
    const [savedCopy, setSavedCopy] = useState<Message | null>(null);
    const saving = useRef(false);
    const bottom = useRef<HTMLDivElement>(null);
    const composer = useRef<ComposerHandle>(null);
    const newestId = useRef<number | null>(null);
    const jumping = useRef(false);
    const meKey = key(me);
    const { public_demo: publicDemo } = usePage<{ public_demo: boolean }>().props;

    const base = chat(`/conversations/${id}`);

    // ------------------------------------------------------------ loading

    const loadPins = useCallback(() => void api<Message[]>('GET', `${base}/pins?limit=100`).then(setPins), [base]);

    useEffect(() => {
        let cancelled = false;
        void (async () => {
            const [loaded, page] = await Promise.all([
                api<Conversation>('GET', base).then(withMembers),
                api<Message[]>('GET', `${base}/messages?limit=${PAGE}`),
            ]);
            if (cancelled) return;
            setConversation(loaded);
            setMessages([...page].reverse());
            setHasOlder(page.length === PAGE);
            void api('POST', `${base}/read`);
        })();
        loadPins();
        return () => {
            cancelled = true;
        };
    }, [base, loadPins]);

    const loadOlder = async () => {
        const oldest = messages[0];
        if (!oldest) return;
        const page = await api<Message[]>('GET', `${base}/messages?limit=${PAGE}&before=${oldest.id}`);
        setMessages((current) => [...[...page].reverse(), ...current]);
        setHasOlder(page.length === PAGE);
    };

    // Jump to a message: page back until it is loaded, then scroll to it.
    const jumpTo = useCallback(
        async (messageId: number) => {
            jumping.current = true;
            let loaded = messages;
            let older = hasOlder;
            for (let tries = 0; !loaded.some((m) => m.id === messageId) && older && tries < 10; tries++) {
                const before = loaded[0]?.id;
                const page = await api<Message[]>(
                    'GET',
                    `${base}/messages?limit=100${before ? `&before=${before}` : ''}`,
                );
                loaded = [...[...page].reverse(), ...loaded];
                older = page.length === 100;
            }
            setMessages(loaded);
            setHasOlder(older);
            requestAnimationFrame(() => {
                const element = document.getElementById(`message-${messageId}`);
                if (!element) {
                    setError("That message isn't here any more.");
                    return;
                }
                element.scrollIntoView({ behavior: 'smooth', block: 'center' });
                setHighlight(messageId);
                setTimeout(() => setHighlight((current) => (current === messageId ? null : current)), 2000);
                setTimeout(() => (jumping.current = false), 500);
            });
        },
        [base, messages, hasOlder],
    );

    const focusKey = focus ? `${focus.messageId}:${focus.nonce}` : null;
    const handledFocus = useRef<string | null>(null);
    useEffect(() => {
        if (!focus || !conversation || handledFocus.current === focusKey) return;
        handledFocus.current = focusKey;
        void jumpTo(focus.messageId);
    }, [focusKey, focus, conversation, jumpTo]);

    // Follow new messages at the bottom, but not older pages or jumps.
    useEffect(() => {
        const newest = messages[messages.length - 1]?.id ?? null;
        const arrived = newest !== newestId.current;
        newestId.current = newest;
        if ((arrived || Object.keys(streams).length > 0) && !jumping.current && !focusPending()) {
            bottom.current?.scrollIntoView({ behavior: 'smooth' });
        }
        function focusPending() {
            return focus !== null && handledFocus.current !== focusKey;
        }
    }, [messages, streams, focus, focusKey]);

    const detailsByKey = useMemo(() => {
        const map: Record<string, Details | null> = {};
        conversation?.participants.forEach((p) => (map[participantKey(p)] = p.details));
        return map;
    }, [conversation]);

    const nameOf = useCallback(
        (senderType: string, senderId: string) => detailsByKey[`${senderType}:${senderId}`]?.name ?? 'Someone',
        [detailsByKey],
    );

    // Everyone else here, mentionable by first name; bots by their handle.
    const mentionable: Mentionable[] = useMemo(
        () =>
            (conversation?.participants ?? [])
                .filter((p) => participantKey(p) !== meKey)
                .map((p) => ({
                    ref: { kind: p.messageable_type, id: p.messageable_id },
                    handle: p.details?.bot
                        ? (p.details.name ?? 'bot').toLowerCase()
                        : (p.details?.name ?? `user${p.messageable_id}`).split(' ')[0],
                    details: p.details,
                })),
        [conversation, meKey],
    );
    const mentionNames = useMemo(() => {
        const names = (conversation?.participants ?? []).map((p) =>
            p.details?.bot ? (p.details.name ?? '').toLowerCase() : (p.details?.name ?? '').split(' ')[0],
        );
        return names.filter(Boolean);
    }, [conversation]);

    const upsert = useCallback((message: Message) => {
        setMessages((current) => {
            const index = current.findIndex((m) => m.id === message.id);
            if (index === -1) {
                // A reply bumps its parent's reply count.
                const withCount = message.reply_to_id
                    ? current.map((m) =>
                          m.id === message.reply_to_id ? { ...m, reply_count: (m.reply_count ?? 0) + 1 } : m,
                      )
                    : current;
                // Messages sent at almost the same moment can arrive in either order.
                return [...withCount, { reactions: [], ...message }].sort((a, b) => a.id - b.id);
            }
            const next = [...current];
            const old = next[index];
            next[index] = {
                ...old,
                ...message,
                reactions: message.reactions ?? old.reactions,
                reply_to: message.reply_to ?? old.reply_to,
                reply_count: message.reply_count ?? old.reply_count,
                pinned: message.pinned ?? old.pinned,
            };
            return next;
        });
    }, []);

    /** A broadcast message has no reply preview or links: fill them in from what's loaded. */
    const fromBroadcast = useCallback(
        (message: Message, attachments: Message['attachments']): Message => {
            const parent = messages.find((m) => m.id === message.reply_to_id);
            return {
                ...message,
                attachments: attachments ?? [],
                reply_to: parent
                    ? {
                          id: parent.id,
                          sender_type: parent.sender_type,
                          sender_id: parent.sender_id,
                          type: parent.type,
                          body: parent.body.slice(0, 200),
                          attachment_count: parent.attachments?.length ?? 0,
                          unsent_at: parent.unsent_at,
                      }
                    : null,
            };
        },
        [messages],
    );
    /** The ids of the messages on screen. */
    const shown = useRef(new Set<number>());
    shown.current = new Set(messages.map((m) => m.id));
    const fromBroadcastRef = useRef(fromBroadcast);
    fromBroadcastRef.current = fromBroadcast;

    const setReadPosition = useCallback((who: string, messageId: number) => {
        setConversation(
            (current) =>
                current && {
                    ...current,
                    participants: current.participants.map((p) =>
                        participantKey(p) === who && (p.last_read_message_id ?? 0) < messageId
                            ? { ...p, last_read_message_id: messageId }
                            : p,
                    ),
                },
        );
    }, []);

    const setPinned = useCallback((messageId: number, pinned: boolean) => {
        setMessages((current) => current.map((m) => (m.id === messageId ? { ...m, pinned } : m)));
    }, []);

    // ------------------------------------------------------------ live events

    const channelName = conversation && conversationChannel(conversation);
    useEffect(() => {
        if (!channelName) return;
        let current = true;
        const channel = echo().private(channelName);
        const reload = () =>
            void api<Conversation>('GET', base)
                .then(withMembers)
                .then((loaded) => current && setConversation(loaded));
        // What was sent before this channel was joined went unheard.
        const catchUp = () => {
            if (!current) return;
            reload();
            void api<Message[]>('GET', `${base}/messages?limit=${PAGE}`).then((page) => {
                if (!current) return;
                setMessages((loaded) => {
                    const newer = new Map(page.map((message) => [message.id, message]));
                    return [...loaded.filter((message) => !newer.has(message.id)), ...page].sort((a, b) => a.id - b.id);
                });
            });
        };
        channel.subscribed(catchUp);
        // Refused: the conversation moved to another channel in the meantime.
        channel.error(() => current && reload());

        // A message too long to broadcast arrives shortened, and an edited
        // one without its text.
        const loadWhole = (messageId: number) =>
            void api<Message[]>('GET', `${base}/messages?before=${messageId + 1}&limit=1`).then(([message]) => {
                if (message?.id === messageId) upsert(message);
            });

        const handlers: Record<string, (event: any) => void> = {
            MessageSent: (e: {
                message: Message;
                sender: Ref;
                attachments: Message['attachments'];
                truncated?: boolean;
            }) => {
                upsert(fromBroadcastRef.current(e.message, e.attachments));
                if (e.truncated) loadWhole(e.message.id);
                setReadPosition(key(e.sender), e.message.id);
                if (key(e.sender) !== meKey && document.hasFocus()) void api('POST', `${base}/read`);
            },
            MessageEdited: (e: { message_id: number }) => {
                if (shown.current.has(e.message_id)) loadWhole(e.message_id);
            },
            MessageUnsent: (e: { message_id: number }) => {
                setMessages((current) =>
                    current.map((m) =>
                        m.id === e.message_id
                            ? {
                                  ...m,
                                  body: '',
                                  data: null,
                                  reactions: [],
                                  attachments: [],
                                  pinned: false,
                                  unsent_at: new Date().toISOString(),
                              }
                            : m,
                    ),
                );
                setPins((current) => current.filter((m) => m.id !== e.message_id));
            },
            MessagesRead: (e: { by: Ref; last_read_message_id: number }) =>
                setReadPosition(key(e.by), e.last_read_message_id),
            MessageReactionAdded: (e: { message_id: number; reaction: string; by: Ref }) =>
                changeReaction(e.message_id, e.reaction, +1, key(e.by) === meKey),
            MessageReactionRemoved: (e: { message_id: number; reaction: string; by: Ref }) =>
                changeReaction(e.message_id, e.reaction, -1, key(e.by) === meKey),
            MessagePinned: (e: { message_id: number }) => {
                setPinned(e.message_id, true);
                loadPins();
            },
            MessageUnpinned: (e: { message_id: number }) => {
                setPinned(e.message_id, false);
                loadPins();
            },
            ConversationUpdated: (e: { name: string | null }) => {
                setConversation((current) => current && { ...current, name: e.name });
                onChanged();
            },
            ParticipantRoleChanged: reload,
            // The last event on this channel, if the version is another: the
            // next ones are on the channel with that version.
            ParticipantsJoined: (e: { channel_version: number }) => {
                if (conversationChannel({ id, channel_version: e.channel_version }) !== channelName)
                    echo().leaveChannel(`private-${channelName}`);
                reload();
            },
            ParticipantsLeft: (e: { participants: Ref[] }) => {
                echo().leaveChannel(`private-${channelName}`);
                if (e.participants.some((p) => key(p) === meKey)) onLeft();
                else reload();
            },
            BotReplyStarted: (e: { stream_id: string; bot: Ref }) =>
                setStreams((s) => ({
                    ...s,
                    [e.stream_id]: {
                        id: e.stream_id,
                        bot: e.bot,
                        text: '',
                        status: null,
                    },
                })),
            BotReplyStatus: (e: { stream_id: string; status: string }) =>
                setStreams((s) =>
                    s[e.stream_id]
                        ? {
                              ...s,
                              [e.stream_id]: {
                                  ...s[e.stream_id],
                                  status: e.status,
                              },
                          }
                        : s,
                ),
            BotReplyDelta: (e: { stream_id: string; delta: string }) =>
                setStreams((s) =>
                    s[e.stream_id]
                        ? {
                              ...s,
                              [e.stream_id]: {
                                  ...s[e.stream_id],
                                  text: s[e.stream_id].text + e.delta,
                                  status: null,
                              },
                          }
                        : s,
                ),
            BotReplyEnded: (e: { stream_id: string; message: Message | null; truncated?: boolean }) => {
                if (e.message) upsert(fromBroadcastRef.current(e.message, []));
                if (e.message && e.truncated) loadWhole(e.message.id);
                setStreams((s) => {
                    const { [e.stream_id]: _, ...rest } = s;
                    return rest;
                });
            },
        };

        Object.entries(handlers).forEach(([event, handler]) => channel.listen(event, handler));
        // The inbox may have joined the channel already.
        catchUp();
        return () => {
            current = false;
            Object.entries(handlers).forEach(([event, handler]) => channel.stopListening(event, handler));
        };
    }, [channelName, id, base, meKey, upsert, setReadPosition, setPinned, loadPins, onLeft, onChanged]);

    // ------------------------------------------------------------ who has it open

    // The package's presence channel: who else has this conversation open.
    // Online status and typing come from the inbox, which hears them for
    // every conversation.
    const version = conversation?.channel_version;
    useEffect(() => {
        if (version === undefined) return;
        const name = `chat.presence.${id}.${version}`;
        echo()
            .join(name)
            .here((members: PresenceMember[]) => setHere(Object.fromEntries(members.map((m) => [key(m), m]))))
            .joining((member: PresenceMember) => setHere((all) => ({ ...all, [key(member)]: member })))
            .leaving((member: PresenceMember) =>
                setHere((all) => {
                    const { [key(member)]: _, ...rest } = all;
                    return rest;
                }),
            );
        return () => echo().leaveChannel(`presence-${name}`);
    }, [id, version]);

    const sendTyping = useTypingSender(id);

    // ------------------------------------------------------------ actions

    function changeReaction(messageId: number, reaction: string, delta: number, byMe: boolean) {
        setMessages((current) =>
            current.map((m) => {
                if (m.id !== messageId) return m;
                const reactions = [...(m.reactions ?? [])];
                const index = reactions.findIndex((r) => r.reaction === reaction);
                if (index === -1 && delta > 0) reactions.push({ reaction, count: 1, reacted: byMe });
                else if (index !== -1) {
                    const r = reactions[index];
                    const count = r.count + delta;
                    if (count <= 0) reactions.splice(index, 1);
                    else
                        reactions[index] = {
                            ...r,
                            count,
                            reacted: byMe ? delta > 0 : r.reacted,
                        };
                }
                return { ...m, reactions };
            }),
        );
    }

    const run = async (action: () => Promise<void>) => {
        try {
            setError(null);
            await action();
        } catch (e) {
            setError((e as Error).message);
        }
    };

    const send = async (body: string, files: File[], mentions: Ref[], replyTo?: number) => {
        setError(null);
        const ids = mentions.filter((m) => m.kind === me.kind).map((m) => m.id);
        let payload: FormData | object;
        if (files.length > 0 && publicDemo) {
            // The public demo never uploads: it sends the files' names and
            // sizes, and everyone sees a placeholder.
            const upload: DemoUpload = {
                auto_body: !body,
                files: files.map((file) => ({
                    name: file.name,
                    size: file.size,
                    is_image: file.type.startsWith('image/'),
                })),
            };
            payload = {
                body: body || (files.length === 1 ? `Shared ${files[0].name}` : `Shared ${files.length} files`),
                type: upload.files.every((file) => file.is_image) ? 'image' : 'file',
                data: { demo_upload: upload },
                mentions: ids,
                reply_to_id: replyTo,
            };
        } else if (files.length > 0) {
            const form = new FormData();
            form.append('body', body);
            files.forEach((file) => form.append('files[]', file));
            ids.forEach((mention) => form.append('mentions[]', String(mention)));
            if (replyTo) form.append('reply_to_id', String(replyTo));
            payload = form;
        } else {
            payload = { body, mentions: ids, reply_to_id: replyTo };
        }
        try {
            sendTyping(false);
            const sent = await api<Message>('POST', `${base}/messages`, payload);
            upsert(sent);
            setReadPosition(meKey, sent.id);
        } catch (e) {
            setError((e as Error).message);
            throw e;
        }
    };

    const notes = conversation !== null && isNotesToSelf(conversation, conversation.participants);

    /** Copies a message to my notes, once however often it is clicked. */
    const save = (message: Message) =>
        run(async () => {
            if (saving.current) return;
            saving.current = true;
            try {
                setSavedCopy(await api<Message>('POST', `${base}/messages/${message.id}/save`));
                // The notes may be new, and have moved up either way.
                onChanged();
            } finally {
                saving.current = false;
            }
        });

    useEffect(() => {
        if (!savedCopy) return;
        const timer = setTimeout(() => setSavedCopy(null), 6000);
        return () => clearTimeout(timer);
    }, [savedCopy]);

    const savedLabel = (message: Message): SavedLabel | undefined => {
        const from = message.saved_from;
        if (!from) return undefined;
        const sender = `${from.sender_type}:${from.sender_id}`;
        const place = placeOf(from.conversation_id);
        return {
            sender:
                sender === meKey
                    ? 'you'
                    : (message.saved_from_details?.name ?? people.find((p) => key(p) === sender)?.name ?? 'someone'),
            place,
            open: place === undefined ? undefined : () => onOpen(from.conversation_id, from.message_id),
        };
    };

    const actions: MessageActions = {
        react: (message, reaction) =>
            void run(async () => {
                const mine = message.reactions?.find((r) => r.reaction === reaction)?.reacted;
                if (mine) {
                    await api('DELETE', `${base}/messages/${message.id}/reactions/${encodeURIComponent(reaction)}`);
                    changeReaction(message.id, reaction, -1, true);
                } else {
                    const result = await api<{ reactions: Reaction[] }>(
                        'POST',
                        `${base}/messages/${message.id}/reactions`,
                        { reaction },
                    );
                    setMessages((current) =>
                        current.map((m) => (m.id === message.id ? { ...m, reactions: result.reactions } : m)),
                    );
                }
            }),
        reply: (message) => setPanel({ kind: 'thread', rootId: message.id }),
        pin: (message) =>
            void run(async () => {
                await api(message.pinned ? 'DELETE' : 'POST', `${base}/messages/${message.id}/pin`);
                setPinned(message.id, !message.pinned);
                loadPins();
            }),
        save: notes ? undefined : (message) => void save(message),
        edit: (message, body) =>
            run(async () => {
                upsert(await api<Message>('PATCH', `${base}/messages/${message.id}`, { body }));
            }),
        unsend: (message) =>
            void run(async () => {
                await api('POST', `${base}/messages/${message.id}/unsend`);
                upsert({
                    ...message,
                    body: '',
                    data: null,
                    reactions: [],
                    attachments: [],
                    pinned: false,
                    unsent_at: new Date().toISOString(),
                });
                setPins((current) => current.filter((m) => m.id !== message.id));
            }),
        deleteForMe: (message) =>
            void run(async () => {
                await api('DELETE', `${base}/messages/${message.id}`);
                setMessages((current) => current.filter((m) => m.id !== message.id));
            }),
        jumpTo: (messageId) => void jumpTo(messageId),
    };

    const mine = conversation?.participant;

    const mute = (minutes: number | null) =>
        run(async () => {
            const row = await api<Participant>('PUT', `${base}/mute`, minutes ? { minutes } : {});
            updateMine(row);
            setMuteMenu(false);
        });
    const unmute = () =>
        run(async () => {
            updateMine(await api<Participant>('DELETE', `${base}/mute`));
            setMuteMenu(false);
        });
    const togglePin = () =>
        run(async () => {
            updateMine(await api<Participant>(mine?.pinned_at ? 'DELETE' : 'PUT', `${base}/pin`));
        });
    function updateMine(row: Participant) {
        setConversation(
            (current) =>
                current && {
                    ...current,
                    participant: { ...current.participant, ...row },
                    participants: current.participants.map((p) => (p.id === row.id ? { ...p, ...row } : p)),
                },
        );
        onChanged();
    }

    // A phone's keyboard shrinks the list: stay at the newest message.
    const list = useRef<HTMLDivElement>(null);
    const atBottom = useRef(true);
    const loaded = conversation !== null;
    useEffect(() => {
        const el = list.current;
        if (!loaded || !el) return;
        const observer = new ResizeObserver(() => {
            if (atBottom.current && !jumping.current) el.scrollTop = el.scrollHeight;
        });
        observer.observe(el);
        return () => observer.disconnect();
    }, [loaded]);

    // ------------------------------------------------------------ render

    if (!conversation) return <div className="m-auto text-slate-400">Loading…</div>;

    const others = conversation.participants.filter((p) => participantKey(p) !== meKey);
    const hereNow = others.filter((p) => participantKey(p) in here);
    const typingNames = typists.filter((k) => k !== meKey).map((k) => detailsByKey[k]?.name ?? k);
    const humans = others.filter((p) => !p.details?.bot);
    const onlineNow = humans.filter((p) => isOnline(presence[participantKey(p)], now));
    const status = conversation.direct_key
        ? humans[0] &&
          (participantKey(humans[0]) in here
              ? 'Here now'
              : (lastSeen(presence[participantKey(humans[0])], now) ?? 'Not seen yet'))
        : [
              `${onlineNow.length} of ${humans.length} online`,
              hereNow.length > 0 && `${hereNow.map((p) => p.details?.name?.split(' ')[0]).join(', ')} here now`,
          ]
              .filter(Boolean)
              .join(' · ');
    // Someone trying the demo alone would wait for an answer that never comes.
    const absent =
        presenceLoaded && conversation.direct_key && humans[0] && onlineNow.length === 0 && hereNow.length === 0
            ? humans[0]
            : undefined;
    const lastMine = [...messages].reverse().find((m) => senderKey(m) === meKey && !m.unsent_at);
    const seenBy = lastMine
        ? others
              .filter((p) => (p.last_read_message_id ?? 0) >= lastMine.id && !p.details?.bot)
              .map((p) => p.details?.name?.split(' ')[0] ?? '')
        : [];
    const muted = isMuted(mine);
    const threadRoot = panel?.kind === 'thread' ? messages.find((m) => m.id === panel.rootId) : undefined;

    // The header's buttons, where there is no room for them.
    const menuActions: SheetAction[] = [
        { label: `Pinned messages (${pins.length})`, onClick: () => setPanel({ kind: 'pins' }) },
        {
            label: mine?.pinned_at ? 'Unpin chat from the top' : 'Pin chat to the top',
            onClick: () => void togglePin(),
        },
        ...(muted
            ? [{ label: 'Unmute', onClick: () => void unmute() }]
            : MUTE_CHOICES.map((choice) => ({
                  label: choice.label,
                  onClick: () => void mute(choice.minutes),
              }))),
        ...(conversation.direct_key
            ? []
            : [{ label: 'Group settings', onClick: () => setPanel({ kind: 'settings' }) }]),
    ];

    return (
        <div className="relative flex min-h-0 flex-1">
            <div
                className="relative flex min-w-0 flex-1 flex-col"
                onDragOver={(e) => {
                    if (e.dataTransfer.types.includes('Files')) {
                        e.preventDefault();
                        setDragging(true);
                    }
                }}
                onDragLeave={(e) => {
                    if (!e.currentTarget.contains(e.relatedTarget as Node)) setDragging(false);
                }}
                onDrop={(e) => {
                    e.preventDefault();
                    setDragging(false);
                    composer.current?.addFiles(Array.from(e.dataTransfer.files));
                    composer.current?.focus();
                }}
            >
                {dragging && (
                    <div className="pointer-events-none absolute inset-2 z-10 flex items-center justify-center rounded-2xl border-2 border-dashed border-indigo-400 bg-indigo-50/80 text-lg font-medium text-indigo-700">
                        Drop files to attach them
                    </div>
                )}
                <header className="flex items-center justify-between gap-2 border-b border-slate-200 bg-white px-2 py-3 md:gap-4 md:px-6">
                    <button
                        type="button"
                        aria-label="Back to the inbox"
                        onClick={onBack}
                        className="h-10 w-10 shrink-0 rounded-lg text-xl text-slate-500 active:bg-slate-100 md:hidden"
                    >
                        ←
                    </button>
                    <div className="min-w-0 flex-1">
                        <h2 className="truncate font-semibold">
                            {title(conversation, conversation.participants, me)}
                            {muted && <span title="Muted"> 🔕</span>}
                        </h2>
                        <p className="truncate text-xs text-slate-500">
                            {typingNames.length > 0 ? (
                                <span className="text-indigo-600">
                                    {conversation.direct_key ? 'typing…' : `${typingNames.join(', ')} typing…`}
                                </span>
                            ) : (
                                (status ?? (notes ? 'Only you can see this' : 'A bot: always around'))
                            )}
                        </p>
                    </div>
                    <div className="flex items-center gap-3">
                        <div className="hidden -space-x-2 sm:flex">
                            {others.map((p) => (
                                <Avatar
                                    key={p.id}
                                    details={p.details}
                                    size={8}
                                    online={p.details?.bot ? undefined : isOnline(presence[participantKey(p)], now)}
                                />
                            ))}
                        </div>
                        <button
                            type="button"
                            aria-label="Conversation actions"
                            aria-haspopup="dialog"
                            onClick={() => setMenu(true)}
                            className="h-10 w-10 shrink-0 rounded-lg text-xl text-slate-500 hover:bg-slate-100 active:bg-slate-100 lg:hidden"
                        >
                            ⋯
                        </button>
                        {menu && (
                            <ActionSheet
                                title="Conversation actions"
                                actions={menuActions}
                                onClose={() => setMenu(false)}
                            />
                        )}
                        <div className="hidden items-center gap-1 text-sm lg:flex">
                            <HeaderButton
                                active={panel?.kind === 'pins'}
                                title="Pinned messages"
                                onClick={() => setPanel(panel?.kind === 'pins' ? null : { kind: 'pins' })}
                            >
                                📌 {pins.length}
                            </HeaderButton>
                            <HeaderButton
                                active={Boolean(mine?.pinned_at)}
                                title={
                                    mine?.pinned_at
                                        ? 'Unpin from the top of your inbox'
                                        : 'Pin to the top of your inbox'
                                }
                                onClick={() => void togglePin()}
                            >
                                {mine?.pinned_at ? 'Unpin chat' : 'Pin chat'}
                            </HeaderButton>
                            <div className="relative">
                                <HeaderButton
                                    active={muted}
                                    title="Notifications"
                                    onClick={() => setMuteMenu(!muteMenu)}
                                >
                                    {muted ? '🔕 Muted' : '🔔'}
                                </HeaderButton>
                                {muteMenu && (
                                    <div className="absolute right-0 z-20 mt-1 w-64 rounded-xl border border-slate-200 bg-white p-1 text-sm shadow-lg">
                                        <p className="px-3 py-2 text-xs text-slate-500">
                                            Muted chats don't email you about unread messages, unless someone @mentions
                                            you.
                                        </p>
                                        {muted ? (
                                            <MenuItem onClick={() => void unmute()}>Unmute</MenuItem>
                                        ) : (
                                            MUTE_CHOICES.map((choice) => (
                                                <MenuItem key={choice.label} onClick={() => void mute(choice.minutes)}>
                                                    {choice.label}
                                                </MenuItem>
                                            ))
                                        )}
                                    </div>
                                )}
                            </div>
                            {!conversation.direct_key && (
                                <HeaderButton
                                    active={panel?.kind === 'settings'}
                                    title="Group settings"
                                    onClick={() => setPanel(panel?.kind === 'settings' ? null : { kind: 'settings' })}
                                >
                                    ⚙
                                </HeaderButton>
                            )}
                        </div>
                    </div>
                </header>

                {pins[0] && (
                    <button
                        type="button"
                        onClick={() => void jumpTo(pins[0].id)}
                        className="flex items-center gap-2 border-b border-amber-200 bg-amber-50 px-4 py-1.5 md:px-6 text-left text-xs text-amber-900 hover:bg-amber-100"
                    >
                        <span>📌</span>
                        <span className="truncate">
                            <span className="font-medium">{nameOf(pins[0].sender_type, pins[0].sender_id)}:</span>{' '}
                            {pins[0].body || 'a file'}
                        </span>
                    </button>
                )}

                <div
                    ref={list}
                    onScroll={(e) => {
                        const { scrollHeight, scrollTop, clientHeight } = e.currentTarget;
                        atBottom.current = scrollHeight - scrollTop - clientHeight < 40;
                    }}
                    className="flex-1 space-y-1 overflow-y-auto overscroll-contain px-3 py-4 md:px-6"
                >
                    {hasOlder && (
                        <button
                            type="button"
                            onClick={loadOlder}
                            className="mx-auto mb-2 block text-sm text-indigo-600 hover:underline"
                        >
                            Load earlier messages
                        </button>
                    )}
                    {messages.map((message, index) => (
                        <MessageItem
                            key={message.id}
                            message={message}
                            mine={senderKey(message) === meKey}
                            grouped={
                                index > 0 &&
                                senderKey(messages[index - 1]) === senderKey(message) &&
                                !message.reply_to_id
                            }
                            details={message.sender_details ?? detailsByKey[senderKey(message)]}
                            nameOf={nameOf}
                            mentionNames={mentionNames}
                            actions={actions}
                            highlighted={highlight === message.id}
                            saved={savedLabel(message)}
                            seenBy={lastMine?.id === message.id ? seenBy : undefined}
                        />
                    ))}

                    {Object.values(streams).map((stream) => {
                        const details = detailsByKey[key(stream.bot)];
                        return (
                            <div key={stream.id} className="flex gap-2 pt-3">
                                <div className="w-8">
                                    <Avatar details={details} size={8} />
                                </div>
                                <div className="flex max-w-[80%] min-w-0 flex-col items-start md:max-w-[70%]">
                                    <span className="mb-0.5 text-xs font-medium text-slate-500">
                                        {details?.name ?? 'Bot'}
                                        <span className="ml-1 rounded bg-indigo-100 px-1 text-indigo-700">bot</span>
                                    </span>
                                    <div className="rounded-2xl bg-white px-3 py-2 text-sm wrap-anywhere whitespace-pre-wrap text-slate-900 shadow-sm">
                                        {stream.text || (
                                            <span className="text-slate-400 italic">{stream.status ?? 'Typing…'}</span>
                                        )}
                                        {stream.text && (
                                            <span className="ml-0.5 inline-block h-4 w-1.5 animate-pulse bg-indigo-400 align-middle" />
                                        )}
                                    </div>
                                </div>
                            </div>
                        );
                    })}
                    <div ref={bottom} />
                </div>

                <footer className="border-t border-slate-200 bg-white px-3 pb-3 md:px-6 md:pt-3">
                    <div className="h-5 text-xs text-slate-500">
                        {typingNames.length > 0 &&
                            `${typingNames.join(', ')} ${typingNames.length === 1 ? 'is' : 'are'} typing…`}
                    </div>
                    {error && <p className="mb-2 text-sm text-rose-600">{error}</p>}
                    {savedCopy && (
                        <p role="status" className="mb-2 text-sm text-emerald-700">
                            🔖 Saved to your notes.{' '}
                            <button
                                type="button"
                                onClick={() => onOpen(savedCopy.conversation_id, savedCopy.id)}
                                className="font-medium underline hover:text-emerald-900"
                            >
                                Open notes
                            </button>
                        </p>
                    )}
                    {absent && (
                        <button
                            type="button"
                            onClick={() => void run(onMessageBot)}
                            className="mb-2 block w-full rounded-lg bg-indigo-50 px-3 py-2 text-left text-sm text-slate-600 hover:bg-indigo-100"
                        >
                            {absent.details?.name?.split(' ')[0] ?? 'This person'} isn't online.{' '}
                            <span className="font-medium text-indigo-700">
                                <span className="underline">Message {bot.name}</span> for an instant reply
                            </span>
                        </button>
                    )}
                    <Composer
                        ref={composer}
                        people={mentionable}
                        onTyping={sendTyping}
                        onSend={(body, files, mentions) => send(body, files, mentions)}
                        placeholder={
                            conversation.direct_key
                                ? isTouch()
                                    ? 'Message'
                                    : 'Message (drop files to attach)'
                                : humans.length < others.length
                                  ? 'Message the group: @ to mention someone, @ada for the bot'
                                  : 'Message the group: @ to mention someone'
                        }
                    />
                </footer>
            </div>

            {panel?.kind === 'thread' && threadRoot && (
                <ThreadPanel
                    key={threadRoot.id}
                    base={base}
                    root={threadRoot}
                    timeline={messages}
                    meKey={meKey}
                    people={mentionable}
                    detailsByKey={detailsByKey}
                    nameOf={nameOf}
                    mentionNames={mentionNames}
                    actions={actions}
                    send={send}
                    onClose={() => setPanel(null)}
                />
            )}
            {panel?.kind === 'pins' && (
                <PinsPanel
                    pins={pins}
                    detailsByKey={detailsByKey}
                    onJump={(messageId) => {
                        if (panelCovers()) setPanel(null);
                        void jumpTo(messageId);
                    }}
                    onUnpin={actions.pin}
                    onClose={() => setPanel(null)}
                />
            )}
            {panel?.kind === 'settings' && (
                <GroupSettings
                    base={base}
                    conversation={conversation}
                    me={me}
                    people={people}
                    onChanged={(updated) => {
                        void withMembers(updated).then(setConversation);
                        onChanged();
                    }}
                    onLeft={onLeft}
                    onClose={() => setPanel(null)}
                />
            )}
        </div>
    );
}

function HeaderButton({
    active,
    title,
    onClick,
    children,
}: {
    active?: boolean;
    title: string;
    onClick: () => void;
    children: ReactNode;
}) {
    return (
        <button
            type="button"
            title={title}
            onClick={onClick}
            className={`rounded-lg px-2 py-1 whitespace-nowrap ${
                active ? 'bg-indigo-50 text-indigo-700' : 'text-slate-500 hover:bg-slate-100'
            }`}
        >
            {children}
        </button>
    );
}

function MenuItem({ onClick, children }: { onClick: () => void; children: ReactNode }) {
    return (
        <button
            type="button"
            onClick={onClick}
            className="block w-full rounded-lg px-3 py-2 text-left hover:bg-slate-50"
        >
            {children}
        </button>
    );
}
