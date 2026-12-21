import { echo } from '@laravel/echo-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import {
    api,
    chat,
    type Conversation,
    type Details,
    key,
    type Message,
    participantKey,
    type Reaction,
    type Ref,
    senderKey,
    timeOf,
    title,
} from '../lib/api';
import Avatar from './Avatar';

const QUICK_REACTIONS = ['👍', '❤️', '😂', '🎉', '😮'];

interface Stream {
    id: string;
    bot: Ref;
    text: string;
    status: string | null;
}

/** What the package's presence channel says about each member. */
interface PresenceMember {
    kind: string;
    id: number;
    details: Details | null;
}

interface Props {
    id: number;
    me: Ref & { name: string };
    onLeft: () => void;
}

export default function ConversationPane({ id, me, onLeft }: Props) {
    const [conversation, setConversation] = useState<Conversation | null>(null);
    const [messages, setMessages] = useState<Message[]>([]);
    const [hasOlder, setHasOlder] = useState(false);
    const [streams, setStreams] = useState<Record<string, Stream>>({});
    const [online, setOnline] = useState<Record<string, PresenceMember>>({});
    const [typing, setTyping] = useState<Record<string, number>>({});
    const [draft, setDraft] = useState('');
    const [editing, setEditing] = useState<{ id: number; body: string } | null>(null);
    const [error, setError] = useState<string | null>(null);
    const bottom = useRef<HTMLDivElement>(null);
    const lastWhisper = useRef(0);
    const meKey = key(me);

    const base = chat(`/conversations/${id}`);

    // ------------------------------------------------------------ loading

    useEffect(() => {
        let cancelled = false;
        void (async () => {
            const [loaded, page] = await Promise.all([
                api<Conversation>('GET', base),
                api<Message[]>('GET', `${base}/messages?limit=30`),
            ]);
            if (cancelled) return;
            setConversation(loaded);
            setMessages([...page].reverse());
            setHasOlder(page.length === 30);
            void api('POST', `${base}/read`);
        })();
        return () => {
            cancelled = true;
        };
    }, [base]);

    const loadOlder = async () => {
        const oldest = messages[0];
        if (!oldest) return;
        const page = await api<Message[]>('GET', `${base}/messages?limit=30&before=${oldest.id}`);
        setMessages((current) => [...[...page].reverse(), ...current]);
        setHasOlder(page.length === 30);
    };

    useEffect(() => {
        bottom.current?.scrollIntoView({ behavior: 'smooth' });
    }, [messages.length, streams]);

    const detailsByKey = useMemo(() => {
        const map: Record<string, Details | null> = {};
        conversation?.participants.forEach((p) => (map[participantKey(p)] = p.details));
        return map;
    }, [conversation]);

    const upsert = useCallback((message: Message) => {
        setMessages((current) => {
            const index = current.findIndex((m) => m.id === message.id);
            if (index === -1) return [...current, { reactions: [], ...message }];
            const next = [...current];
            next[index] = { ...next[index], ...message, reactions: message.reactions ?? next[index].reactions };
            return next;
        });
    }, []);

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

    // ------------------------------------------------------------ live events

    useEffect(() => {
        const channel = echo().private(`chat.conversations.${id}`);
        const reload = () => void api<Conversation>('GET', base).then(setConversation);

        const handlers: Record<string, (event: any) => void> = {
            MessageSent: (e: { message: Message; sender: Ref }) => {
                upsert(e.message);
                setReadPosition(key(e.sender), e.message.id);
                setTyping((t) => {
                    const { [key(e.sender)]: _, ...rest } = t;
                    return rest;
                });
                if (key(e.sender) !== meKey && document.hasFocus()) void api('POST', `${base}/read`);
            },
            MessageEdited: (e: { message: Message }) => upsert(e.message),
            MessageUnsent: (e: { message_id: number }) =>
                setMessages((current) =>
                    current.map((m) =>
                        m.id === e.message_id
                            ? { ...m, body: '', data: null, reactions: [], unsent_at: new Date().toISOString() }
                            : m,
                    ),
                ),
            MessagesRead: (e: { by: Ref; last_read_message_id: number }) =>
                setReadPosition(key(e.by), e.last_read_message_id),
            MessageReactionAdded: (e: { message_id: number; reaction: string; by: Ref }) =>
                changeReaction(e.message_id, e.reaction, +1, key(e.by) === meKey),
            MessageReactionRemoved: (e: { message_id: number; reaction: string; by: Ref }) =>
                changeReaction(e.message_id, e.reaction, -1, key(e.by) === meKey),
            ParticipantsJoined: reload,
            ParticipantsLeft: (e: { participants: Ref[] }) => {
                if (e.participants.some((p) => key(p) === meKey)) {
                    echo().leaveChannel(`private-chat.conversations.${id}`);
                    onLeft();
                } else reload();
            },
            BotReplyStarted: (e: { stream_id: string; bot: Ref }) =>
                setStreams((s) => ({ ...s, [e.stream_id]: { id: e.stream_id, bot: e.bot, text: '', status: null } })),
            BotReplyStatus: (e: { stream_id: string; status: string }) =>
                setStreams((s) =>
                    s[e.stream_id] ? { ...s, [e.stream_id]: { ...s[e.stream_id], status: e.status } } : s,
                ),
            BotReplyDelta: (e: { stream_id: string; delta: string }) =>
                setStreams((s) =>
                    s[e.stream_id]
                        ? {
                              ...s,
                              [e.stream_id]: { ...s[e.stream_id], text: s[e.stream_id].text + e.delta, status: null },
                          }
                        : s,
                ),
            BotReplyEnded: (e: { stream_id: string; message: Message | null }) => {
                if (e.message) upsert(e.message);
                setStreams((s) => {
                    const { [e.stream_id]: _, ...rest } = s;
                    return rest;
                });
            },
        };

        Object.entries(handlers).forEach(([event, handler]) => channel.listen(event, handler));
        return () => {
            Object.entries(handlers).forEach(([event, handler]) => channel.stopListening(event, handler));
        };
    }, [id, base, meKey, upsert, setReadPosition, onLeft]);

    // ------------------------------------------------------------ presence and typing

    useEffect(() => {
        const name = `chat.presence.${id}`;
        const channel = echo().join(name);
        channel
            .here((members: PresenceMember[]) => setOnline(Object.fromEntries(members.map((m) => [key(m), m]))))
            .joining((member: PresenceMember) => setOnline((all) => ({ ...all, [key(member)]: member })))
            .leaving((member: PresenceMember) =>
                setOnline((all) => {
                    const { [key(member)]: _, ...rest } = all;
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
    }, [id]);

    // Forget typists who went quiet without saying so.
    useEffect(() => {
        const timer = setInterval(() => {
            const now = Date.now();
            setTyping((t) => {
                const fresh = Object.fromEntries(Object.entries(t).filter(([, at]) => now - at < 5000));
                return Object.keys(fresh).length === Object.keys(t).length ? t : fresh;
            });
        }, 1000);
        return () => clearInterval(timer);
    }, []);

    const whisper = (isTyping: boolean) => {
        const now = Date.now();
        if (isTyping && now - lastWhisper.current < 2500) return;
        lastWhisper.current = isTyping ? now : 0;
        echo().join(`chat.presence.${id}`).whisper('typing', { id: meKey, typing: isTyping });
    };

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
                    else reactions[index] = { ...r, count, reacted: byMe ? delta > 0 : r.reacted };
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

    const send = () =>
        run(async () => {
            const body = draft.trim();
            if (!body) return;
            setDraft('');
            whisper(false);
            const sent = await api<Message>('POST', `${base}/messages`, { body });
            upsert(sent);
            setReadPosition(meKey, sent.id);
        });

    const toggleReaction = (message: Message, reaction: string) =>
        run(async () => {
            const mine = message.reactions?.find((r) => r.reaction === reaction)?.reacted;
            if (mine) {
                await api('DELETE', `${base}/messages/${message.id}/reactions/${encodeURIComponent(reaction)}`);
                changeReaction(message.id, reaction, -1, true);
            } else {
                const result = await api<{ reactions: Reaction[] }>(
                    'POST',
                    `${base}/messages/${message.id}/reactions`,
                    {
                        reaction,
                    },
                );
                upsert({ ...message, reactions: result.reactions });
            }
        });

    const saveEdit = () =>
        run(async () => {
            if (!editing) return;
            const edited = await api<Message>('PATCH', `${base}/messages/${editing.id}`, { body: editing.body });
            upsert(edited);
            setEditing(null);
        });

    const unsend = (message: Message) =>
        run(async () => {
            await api('POST', `${base}/messages/${message.id}/unsend`);
            upsert({ ...message, body: '', data: null, reactions: [], unsent_at: new Date().toISOString() });
        });

    const deleteForMe = (message: Message) =>
        run(async () => {
            await api('DELETE', `${base}/messages/${message.id}`);
            setMessages((current) => current.filter((m) => m.id !== message.id));
        });

    // ------------------------------------------------------------ render

    if (!conversation) return <div className="m-auto text-slate-400">Loading…</div>;

    const others = conversation.participants.filter((p) => participantKey(p) !== meKey);
    const onlineKeys = new Set(Object.keys(online));
    const typists = Object.keys(typing)
        .filter((k) => k !== meKey)
        .map((k) => detailsByKey[k]?.name ?? k);
    const lastMine = [...messages].reverse().find((m) => senderKey(m) === meKey && !m.unsent_at);
    const seenBy = lastMine
        ? others.filter((p) => (p.last_read_message_id ?? 0) >= lastMine.id && !p.details?.bot)
        : [];

    return (
        <>
            <header className="flex items-center justify-between border-b border-slate-200 bg-white px-6 py-3">
                <div>
                    <h2 className="font-semibold">{title(conversation, conversation.participants, me)}</h2>
                    <p className="text-xs text-slate-500">
                        {others.filter((p) => onlineKeys.has(participantKey(p))).length > 0
                            ? `${others
                                  .filter((p) => onlineKeys.has(participantKey(p)))
                                  .map((p) => p.details?.name)
                                  .join(', ')} here now`
                            : 'Nobody else here right now'}
                    </p>
                </div>
                <div className="flex -space-x-2">
                    {others.map((p) => (
                        <Avatar
                            key={p.id}
                            details={p.details}
                            size={8}
                            online={p.details?.bot ? undefined : onlineKeys.has(participantKey(p))}
                        />
                    ))}
                </div>
            </header>

            <div className="flex-1 space-y-1 overflow-y-auto px-6 py-4">
                {hasOlder && (
                    <button
                        type="button"
                        onClick={loadOlder}
                        className="mx-auto mb-2 block text-sm text-indigo-600 hover:underline"
                    >
                        Load earlier messages
                    </button>
                )}
                {messages.map((message, index) => {
                    const mine = senderKey(message) === meKey;
                    const details = message.sender_details ?? detailsByKey[senderKey(message)];
                    const grouped = index > 0 && senderKey(messages[index - 1]) === senderKey(message);
                    return (
                        <div
                            key={message.id}
                            className={`group flex gap-2 ${mine ? 'flex-row-reverse' : ''} ${grouped ? '' : 'pt-3'}`}
                        >
                            <div className="w-8">{!grouped && !mine && <Avatar details={details} size={8} />}</div>
                            <div className={`flex max-w-[70%] flex-col ${mine ? 'items-end' : 'items-start'}`}>
                                {!grouped && !mine && (
                                    <span className="mb-0.5 text-xs font-medium text-slate-500">
                                        {details?.name}
                                        {details?.bot && (
                                            <span className="ml-1 rounded bg-indigo-100 px-1 text-indigo-700">bot</span>
                                        )}
                                    </span>
                                )}
                                {editing?.id === message.id ? (
                                    <div className="flex w-80 flex-col gap-1">
                                        <textarea
                                            autoFocus
                                            value={editing.body}
                                            onChange={(e) => setEditing({ ...editing, body: e.target.value })}
                                            onKeyDown={(e) => {
                                                if (e.key === 'Enter' && !e.shiftKey) {
                                                    e.preventDefault();
                                                    void saveEdit();
                                                }
                                                if (e.key === 'Escape') setEditing(null);
                                            }}
                                            className="rounded-xl border border-indigo-300 px-3 py-2 text-sm"
                                        />
                                        <span className="text-xs text-slate-400">Enter to save, Esc to cancel</span>
                                    </div>
                                ) : message.unsent_at ? (
                                    <div className="rounded-2xl border border-dashed border-slate-300 px-3 py-2 text-sm text-slate-400 italic">
                                        {mine ? 'You unsent a message' : 'This message was unsent'}
                                    </div>
                                ) : (
                                    <div
                                        className={`rounded-2xl px-3 py-2 text-sm whitespace-pre-wrap ${
                                            mine ? 'bg-indigo-600 text-white' : 'bg-white text-slate-900 shadow-sm'
                                        }`}
                                    >
                                        {message.body}
                                    </div>
                                )}
                                {(message.reactions?.length ?? 0) > 0 && (
                                    <div className="mt-1 flex gap-1">
                                        {message.reactions!.map((r) => (
                                            <button
                                                type="button"
                                                key={r.reaction}
                                                onClick={() => toggleReaction(message, r.reaction)}
                                                className={`rounded-full border px-2 text-xs ${
                                                    r.reacted
                                                        ? 'border-indigo-300 bg-indigo-50'
                                                        : 'border-slate-200 bg-white'
                                                }`}
                                            >
                                                {r.reaction} {r.count}
                                            </button>
                                        ))}
                                    </div>
                                )}
                                <span className="mt-0.5 text-[11px] text-slate-400">
                                    {timeOf(message.created_at)}
                                    {message.edited_at && !message.unsent_at && ' · edited'}
                                    {lastMine?.id === message.id && seenBy.length > 0 && (
                                        <> · Seen by {seenBy.map((p) => p.details?.name?.split(' ')[0]).join(', ')}</>
                                    )}
                                </span>
                            </div>
                            {!message.unsent_at && editing?.id !== message.id && (
                                <div className="invisible flex items-center gap-0.5 self-center group-hover:visible">
                                    {QUICK_REACTIONS.map((r) => (
                                        <button
                                            type="button"
                                            key={r}
                                            onClick={() => toggleReaction(message, r)}
                                            className="rounded px-1 hover:bg-slate-200"
                                        >
                                            {r}
                                        </button>
                                    ))}
                                    {mine && (
                                        <>
                                            <button
                                                type="button"
                                                onClick={() => setEditing({ id: message.id, body: message.body })}
                                                className="rounded px-1.5 text-xs text-slate-500 hover:bg-slate-200"
                                            >
                                                Edit
                                            </button>
                                            <button
                                                type="button"
                                                onClick={() => unsend(message)}
                                                className="rounded px-1.5 text-xs text-slate-500 hover:bg-slate-200"
                                            >
                                                Unsend
                                            </button>
                                        </>
                                    )}
                                    <button
                                        type="button"
                                        onClick={() => deleteForMe(message)}
                                        className="rounded px-1.5 text-xs text-slate-500 hover:bg-slate-200"
                                    >
                                        Delete for me
                                    </button>
                                </div>
                            )}
                        </div>
                    );
                })}

                {Object.values(streams).map((stream) => {
                    const details = detailsByKey[key(stream.bot)];
                    return (
                        <div key={stream.id} className="flex gap-2 pt-3">
                            <div className="w-8">
                                <Avatar details={details} size={8} />
                            </div>
                            <div className="flex max-w-[70%] flex-col items-start">
                                <span className="mb-0.5 text-xs font-medium text-slate-500">
                                    {details?.name ?? 'Bot'}
                                    <span className="ml-1 rounded bg-indigo-100 px-1 text-indigo-700">bot</span>
                                </span>
                                <div className="rounded-2xl bg-white px-3 py-2 text-sm whitespace-pre-wrap text-slate-900 shadow-sm">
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

            <footer className="border-t border-slate-200 bg-white px-6 py-3">
                <div className="h-5 text-xs text-slate-500">
                    {typists.length > 0 && `${typists.join(', ')} ${typists.length === 1 ? 'is' : 'are'} typing…`}
                </div>
                {error && <p className="mb-2 text-sm text-rose-600">{error}</p>}
                <form
                    onSubmit={(e) => {
                        e.preventDefault();
                        void send();
                    }}
                    className="flex gap-2"
                >
                    <input
                        value={draft}
                        onChange={(e) => {
                            setDraft(e.target.value);
                            if (e.target.value) whisper(true);
                        }}
                        placeholder={
                            conversation.direct_key ? 'Message' : 'Message the group (mention @ada for the bot)'
                        }
                        className="flex-1 rounded-xl border border-slate-300 px-4 py-2 text-sm focus:border-indigo-400 focus:outline-none"
                    />
                    <button
                        type="submit"
                        className="rounded-xl bg-indigo-600 px-4 py-2 text-sm font-medium text-white hover:bg-indigo-500"
                    >
                        Send
                    </button>
                </form>
            </footer>
        </>
    );
}
