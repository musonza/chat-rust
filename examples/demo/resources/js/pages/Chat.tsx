import { Head, router } from '@inertiajs/react';
import { echo, useConnectionStatus } from '@laravel/echo-react';
import { useCallback, useEffect, useRef, useState } from 'react';

import Avatar from '../components/Avatar';
import ConversationPane from '../components/ConversationPane';
import NewConversation from '../components/NewConversation';
import { api, chat, type InboxEntry, key, participantKey, type Ref, title } from '../lib/api';

interface Props {
    me: Ref & { name: string };
    people: (Ref & { name: string })[];
    bot: Ref & { name: string };
}

export default function Chat({ me, people, bot }: Props) {
    const [inbox, setInbox] = useState<InboxEntry[]>([]);
    const [openId, setOpenId] = useState<number | null>(null);
    const [creating, setCreating] = useState(false);
    const status = useConnectionStatus();
    const openRef = useRef(openId);
    openRef.current = openId;

    const loadInbox = useCallback(async () => {
        const entries = await api<InboxEntry[]>('GET', chat('/conversations?limit=50'));
        setInbox(entries);
        setOpenId((current) => current ?? entries[0]?.conversation.id ?? null);
    }, []);

    useEffect(() => {
        void loadInbox();
    }, [loadInbox]);

    // My own channel says when I'm added to (or removed from) a conversation.
    useEffect(() => {
        const channel = echo().private(`chat.participants.${me.kind}.${me.id}`);
        const refresh = () => void loadInbox();
        channel.listen('ParticipantsJoined', refresh).listen('ParticipantsLeft', refresh);
        return () => {
            channel.stopListening('ParticipantsJoined', refresh).stopListening('ParticipantsLeft', refresh);
        };
    }, [me, loadInbox]);

    // Every conversation in the inbox: new messages bump it to the top and,
    // unless it's open, add to its unread count.
    const ids = inbox.map((entry) => entry.conversation.id).join(',');
    useEffect(() => {
        const channels = ids ? ids.split(',').map((id) => echo().private(`chat.conversations.${id}`)) : [];
        const onMessage = (event: {
            conversation_id: number;
            sender: Ref;
            message: { created_at: string; id: number };
        }) => {
            setInbox((entries) => {
                const index = entries.findIndex((entry) => entry.conversation.id === event.conversation_id);
                if (index === -1) return entries;
                const entry = entries[index];
                const mine = key(event.sender) === key(me);
                const updated: InboxEntry = {
                    ...entry,
                    conversation: {
                        ...entry.conversation,
                        last_message_id: event.message.id,
                        last_message_at: event.message.created_at,
                    },
                    unread_count:
                        mine || openRef.current === event.conversation_id ? entry.unread_count : entry.unread_count + 1,
                };
                return [updated, ...entries.filter((_, i) => i !== index)];
            });
        };
        channels.forEach((channel) => channel.listen('MessageSent', onMessage));
        return () => channels.forEach((channel) => channel.stopListening('MessageSent', onMessage));
    }, [ids, me]);

    const open = (id: number) => {
        setOpenId(id);
        setInbox((entries) =>
            entries.map((entry) => (entry.conversation.id === id ? { ...entry, unread_count: 0 } : entry)),
        );
    };

    const started = async (id: number) => {
        setCreating(false);
        await loadInbox();
        open(id);
    };

    return (
        <>
            <Head title="Chat" />
            <div className="flex h-screen bg-slate-100 text-slate-900">
                <aside className="flex w-80 shrink-0 flex-col border-r border-slate-200 bg-white">
                    <header className="flex items-center justify-between border-b border-slate-200 px-4 py-3">
                        <div>
                            <div className="font-semibold">{me.name}</div>
                            <div className="flex items-center gap-1.5 text-xs text-slate-500">
                                <span
                                    className={`h-1.5 w-1.5 rounded-full ${status === 'connected' ? 'bg-emerald-500' : 'bg-amber-400'}`}
                                />
                                {status === 'connected' ? 'Live' : status}
                            </div>
                        </div>
                        <div className="flex gap-2">
                            <button
                                type="button"
                                onClick={() => setCreating(true)}
                                className="rounded-lg bg-indigo-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-indigo-500"
                            >
                                New
                            </button>
                            <button
                                type="button"
                                onClick={() => router.post('/logout')}
                                className="rounded-lg px-2 py-1.5 text-sm text-slate-500 hover:bg-slate-100"
                            >
                                Sign out
                            </button>
                        </div>
                    </header>
                    <ul className="flex-1 overflow-y-auto">
                        {inbox.map((entry) => {
                            const others = entry.participants.filter((p) => participantKey(p) !== key(me));
                            const name = title(entry.conversation, entry.participants, me);
                            const active = entry.conversation.id === openId;
                            return (
                                <li key={entry.conversation.id}>
                                    <button
                                        type="button"
                                        onClick={() => open(entry.conversation.id)}
                                        className={`flex w-full items-center gap-3 px-4 py-3 text-left ${active ? 'bg-indigo-50' : 'hover:bg-slate-50'}`}
                                    >
                                        {entry.conversation.direct_key ? (
                                            <Avatar details={others[0]?.details} />
                                        ) : (
                                            <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-slate-200 text-sm font-semibold text-slate-600">
                                                #
                                            </span>
                                        )}
                                        <span className="min-w-0 flex-1">
                                            <span className="block truncate font-medium">{name}</span>
                                            <span className="block truncate text-xs text-slate-500">
                                                {entry.conversation.direct_key
                                                    ? 'Direct message'
                                                    : `${entry.participants.length} members`}
                                            </span>
                                        </span>
                                        {entry.unread_count > 0 && (
                                            <span className="rounded-full bg-indigo-600 px-2 py-0.5 text-xs font-semibold text-white">
                                                {entry.unread_count}
                                            </span>
                                        )}
                                    </button>
                                </li>
                            );
                        })}
                    </ul>
                </aside>
                <main className="flex min-w-0 flex-1 flex-col">
                    {openId ? (
                        <ConversationPane key={openId} id={openId} me={me} onLeft={loadInbox} />
                    ) : (
                        <div className="m-auto text-slate-500">Pick a conversation, or start a new one.</div>
                    )}
                </main>
            </div>
            {creating && (
                <NewConversation people={people} bot={bot} onClose={() => setCreating(false)} onStarted={started} />
            )}
        </>
    );
}
