import { Head, Link, router, usePage } from '@inertiajs/react';
import { echo, useConnectionStatus } from '@laravel/echo-react';
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';

import Avatar from '../components/Avatar';
import ConversationPane from '../components/ConversationPane';
import DemoBanner from '../components/DemoBanner';
import LibraryLinks from '../components/LibraryLinks';
import { MessageHit } from '../components/MessageItem';
import NewConversation from '../components/NewConversation';
import PrivateLink from '../components/PrivateLink';
import {
    api,
    chat,
    conversationChannel,
    type Details,
    type InboxEntry,
    isMuted,
    isNotesToSelf,
    key,
    type Message,
    participantKey,
    type Ref,
    senderKey,
    title,
} from '../lib/api';
import { isOnline, lastSeen, usePresenceAndTyping } from '../lib/presence';
import { isPhone } from '../lib/screen';

interface Props {
    me: Ref & { name: string };
    people: (Ref & { name: string })[];
    bot: Ref & { name: string };
    /** The link to this visitor's own copy of the demo, if they have one. */
    join_url: string | null;
}

/** How many conversations the inbox loads at a time. */
const PAGE = 50;

type Tab = 'chats' | 'mentions';

export default function Chat({ me, people, bot, join_url }: Props) {
    // Who can be in a conversation: Ada joins groups like anyone else.
    const addable = useMemo(() => [...people, bot], [people, bot]);
    // Who the private link suggests being in the second window.
    const other = people[0]?.name.split(' ')[0] ?? 'someone else';
    const [inbox, setInbox] = useState<InboxEntry[]>([]);
    const [hasMore, setHasMore] = useState(false);
    const [openId, setOpenId] = useState<number | null>(null);
    const [focus, setFocus] = useState<{
        messageId: number;
        nonce: number;
    } | null>(null);
    const [creating, setCreating] = useState(false);
    const [sharing, setSharing] = useState(false);
    const { status: notice } = usePage<{ status: string | null }>().props;
    const [noticeClosed, setNoticeClosed] = useState(false);
    const [tab, setTab] = useState<Tab>('chats');
    const [query, setQuery] = useState('');
    const [results, setResults] = useState<Message[] | null>(null);
    const [mentions, setMentions] = useState<Message[]>([]);
    const status = useConnectionStatus();
    const openRef = useRef(openId);
    openRef.current = openId;

    const loadInbox = useCallback(async () => {
        const entries = await api<InboxEntry[]>('GET', chat(`/conversations?limit=${PAGE}`));
        setInbox(entries);
        setHasMore(entries.length === PAGE);
        // Unread notification emails link here with ?conversation=.
        const linked = Number(new URLSearchParams(window.location.search).get('conversation'));
        setOpenId(
            (current) =>
                current ??
                entries.find((entry) => entry.conversation.id === linked)?.conversation.id ??
                // On a phone the inbox comes first.
                (isPhone() ? null : entries[0]?.conversation.id) ??
                null,
        );
    }, []);

    /** On a phone, whether going back in the browser's history shows the inbox. */
    const cameFromInbox = useRef(false);
    const closeOnPhone = useCallback(() => {
        cameFromInbox.current = false;
        router.replace({ url: '/chat', preserveState: true, preserveScroll: true });
        setOpenId(null);
    }, []);
    const backToInbox = () => (cameFromInbox.current ? window.history.back() : closeOnPhone());

    /** After leaving the open conversation: shows the first one left, or on a phone the inbox. */
    const closeLeft = useCallback(() => {
        if (isPhone()) closeOnPhone();
        else setOpenId(null);
        void loadInbox();
    }, [loadInbox, closeOnPhone]);

    const loadMore = async () => {
        const last = inbox[inbox.length - 1];
        if (!last) return;
        const page = await api<InboxEntry[]>(
            'GET',
            chat(`/conversations?limit=${PAGE}&before=${encodeURIComponent(last.cursor)}`),
        );
        // One that has moved since the page before may come again.
        setInbox((entries) => {
            const listed = new Set(entries.map((entry) => entry.conversation.id));
            return [...entries, ...page.filter((entry) => !listed.has(entry.conversation.id))];
        });
        setHasMore(page.length === PAGE);
    };

    const loadMentions = useCallback(async () => {
        setMentions(await api<Message[]>('GET', chat('/mentions?limit=50')));
    }, []);

    useEffect(() => {
        void loadInbox();
        void loadMentions();
    }, [loadInbox, loadMentions]);

    // My own channel: added to or removed from a conversation, or mentioned.
    useEffect(() => {
        const channel = echo().private(`chat.participants.${me.kind}.${me.id}`);
        const refresh = () => void loadInbox();
        const mentioned = (event: { conversation_id: number }) => {
            void loadMentions();
            if (openRef.current === event.conversation_id) return;
            setInbox((entries) =>
                entries.map((entry) =>
                    entry.conversation.id === event.conversation_id
                        ? {
                              ...entry,
                              unread_mention_count: entry.unread_mention_count + 1,
                          }
                        : entry,
                ),
            );
        };
        channel
            .listen('ParticipantsJoined', refresh)
            .listen('ParticipantsLeft', refresh)
            .listen('ParticipantsMentioned', mentioned);
        return () => {
            channel
                .stopListening('ParticipantsJoined', refresh)
                .stopListening('ParticipantsLeft', refresh)
                .stopListening('ParticipantsMentioned', mentioned);
        };
    }, [me, loadInbox, loadMentions]);

    // Every conversation in the inbox: new messages bump it to the top
    // (below pinned ones) and, unless it's open, add to its unread count.
    const names = inbox.map((entry) => conversationChannel(entry.conversation)).join(' ');
    const channelNames = useMemo(() => (names ? names.split(' ') : []), [names]);
    const { presence, presenceLoaded, typistsIn, now } = usePresenceAndTyping(me, channelNames);
    // Conversations that are moving to a new channel, because of who left or joined.
    const moving = useRef(new Set<number>());
    useEffect(() => {
        let current = true;
        const refresh = () => void loadInbox();
        const channels = channelNames.map((name) => {
            const channel = echo().private(name);
            // What was sent before the new channel was joined went unheard.
            if (moving.current.delete(Number(name.split('.')[2]))) channel.subscribed(refresh);
            // Refused: it moved while this page was offline.
            return channel.error(() => current && refresh());
        });
        const onMembers = (event: { conversation_id: number; channel_version: number }) => {
            const { conversation_id: id, channel_version } = event;
            const before = channelNames.find((name) => name.startsWith(`chat.conversations.${id}.`));
            if (before && before !== conversationChannel({ id, channel_version })) {
                echo().leaveChannel(`private-${before}`);
                moving.current.add(id);
            }
            refresh();
        };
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
                const rest = entries.filter((_, i) => i !== index);
                const pinned = updated.participant.pinned_at ? 0 : rest.filter((e) => e.participant.pinned_at).length;
                return [...rest.slice(0, pinned), updated, ...rest.slice(pinned)];
            });
        };
        const onRenamed = (event: { conversation_id: number; name: string | null }) =>
            setInbox((entries) =>
                entries.map((entry) =>
                    entry.conversation.id === event.conversation_id
                        ? {
                              ...entry,
                              conversation: {
                                  ...entry.conversation,
                                  name: event.name,
                              },
                          }
                        : entry,
                ),
            );
        channels.forEach((channel) =>
            channel
                .listen('MessageSent', onMessage)
                .listen('ConversationUpdated', onRenamed)
                .listen('ParticipantsJoined', onMembers)
                .listen('ParticipantsLeft', onMembers),
        );
        return () => {
            current = false;
            channels.forEach((channel) =>
                channel
                    .stopListening('MessageSent', onMessage)
                    .stopListening('ConversationUpdated', onRenamed)
                    .stopListening('ParticipantsJoined', onMembers)
                    .stopListening('ParticipantsLeft', onMembers),
            );
        };
    }, [channelNames, me, loadInbox]);

    // Search every conversation as you type.
    useEffect(() => {
        const q = query.trim();
        if (!q) {
            setResults(null);
            return;
        }
        const timer = setTimeout(() => {
            void api<Message[]>('GET', chat(`/messages/search?q=${encodeURIComponent(q)}&limit=30`))
                .then(setResults)
                .catch(() => setResults([]));
        }, 250);
        return () => clearTimeout(timer);
    }, [query]);

    const open = (id: number, messageId?: number) => {
        if (isPhone()) {
            // So the phone's own back button returns to the inbox.
            const visit = { url: `/chat?conversation=${id}`, preserveState: true, preserveScroll: true };
            if (openId === null) {
                cameFromInbox.current = true;
                router.push(visit);
            } else {
                router.replace(visit);
            }
        }
        setOpenId(id);
        setFocus(messageId ? { messageId, nonce: Date.now() } : null);
        setInbox((entries) =>
            entries.map((entry) =>
                entry.conversation.id === id ? { ...entry, unread_count: 0, unread_mention_count: 0 } : entry,
            ),
        );
    };

    const started = async (id: number) => {
        setCreating(false);
        await loadInbox();
        open(id);
    };

    /** Opens my chat with Ada, starting it if there is none. */
    const messageBot = async () => {
        const { id } = await api<{ id: number }>('POST', chat('/conversations'), {
            participant_ids: [{ kind: bot.kind, id: bot.id }],
            direct: true,
        });
        await started(id);
    };

    const entryFor = (conversationId: number) => inbox.find((entry) => entry.conversation.id === conversationId);
    const placeOf = (conversationId: number) => {
        const entry = entryFor(conversationId);
        return entry ? title(entry.conversation, entry.participants, me) : undefined;
    };
    const detailsOf = (message: Message) =>
        message.sender_details ??
        entryFor(message.conversation_id)?.participants.find((p) => participantKey(p) === senderKey(message))?.details;

    const mentionBadge = inbox.reduce((sum, entry) => sum + entry.unread_mention_count, 0);
    const words = query.trim().split(/\s+/).filter(Boolean);

    return (
        <>
            <Head title="Chat demo" />
            <div className="flex h-dvh flex-col bg-slate-100 text-slate-900">
                <DemoBanner />
                <div className="flex min-h-0 flex-1">
                    <aside
                        className={`w-full shrink-0 flex-col border-r border-slate-200 bg-white md:flex md:w-80 ${openId ? 'hidden' : 'flex'}`}
                    >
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
                            <div className="flex gap-1">
                                <button
                                    type="button"
                                    onClick={() => setCreating(true)}
                                    className="rounded-lg bg-indigo-600 px-3 py-1.5 text-sm font-medium text-white hover:bg-indigo-500"
                                >
                                    New
                                </button>
                                <Link
                                    href="/mailbox"
                                    title="The emails people get about unread messages"
                                    className="rounded-lg px-2 py-1.5 text-sm text-slate-500 hover:bg-slate-100"
                                >
                                    ✉️
                                </Link>
                                <button
                                    type="button"
                                    onClick={() => router.post('/logout')}
                                    className="rounded-lg px-2 py-1.5 text-sm text-slate-500 hover:bg-slate-100"
                                >
                                    Sign out
                                </button>
                            </div>
                        </header>
                        {notice && !noticeClosed && (
                            <div className="flex items-start gap-2 border-b border-amber-200 bg-amber-50 px-4 py-2 text-sm text-amber-800">
                                <p role="status" className="flex-1">
                                    {notice}
                                </p>
                                <button type="button" aria-label="Dismiss" onClick={() => setNoticeClosed(true)}>
                                    ✕
                                </button>
                            </div>
                        )}
                        {join_url && (
                            <button
                                type="button"
                                onClick={() => setSharing(true)}
                                className="border-b border-slate-200 bg-indigo-50 px-4 py-2 text-left text-sm font-medium text-indigo-700 hover:bg-indigo-100"
                            >
                                Chat with yourself as {other}:{' '}
                                <span className="whitespace-nowrap">
                                    <span className="underline">Get your private link</span> →
                                </span>
                                <span className="mt-0.5 block text-xs font-normal text-balance text-slate-600">
                                    Open it in an incognito window or send it to a friend
                                </span>
                            </button>
                        )}
                        <div className="border-b border-slate-200 p-3">
                            <input
                                type="search"
                                value={query}
                                onChange={(e) => setQuery(e.target.value)}
                                placeholder="Search all messages"
                                className="w-full rounded-lg border border-slate-300 bg-slate-50 px-3 py-1.5 text-sm focus:border-indigo-400 focus:bg-white focus:outline-none"
                            />
                            {results === null && (
                                <div className="mt-3 flex gap-1 text-sm">
                                    <TabButton active={tab === 'chats'} onClick={() => setTab('chats')}>
                                        Chats
                                    </TabButton>
                                    <TabButton active={tab === 'mentions'} onClick={() => setTab('mentions')}>
                                        Mentions
                                        {mentionBadge > 0 && (
                                            <span className="ml-1.5 rounded-full bg-amber-500 px-1.5 text-xs font-semibold text-white">
                                                {mentionBadge}
                                            </span>
                                        )}
                                    </TabButton>
                                </div>
                            )}
                        </div>

                        {results !== null ? (
                            <HitList
                                empty={`No messages match “${query.trim()}”.`}
                                heading={`${results.length}${results.length === 30 ? '+' : ''} result${results.length === 1 ? '' : 's'}`}
                                messages={results}
                                names={words}
                                detailsOf={detailsOf}
                                placeOf={placeOf}
                                onPick={(message) => open(message.conversation_id, message.id)}
                            />
                        ) : tab === 'mentions' ? (
                            <HitList
                                empty="Nobody has mentioned you yet. Try @Alice in a group as someone else."
                                messages={mentions}
                                names={[`@${me.name.split(' ')[0]}`]}
                                detailsOf={detailsOf}
                                placeOf={placeOf}
                                onPick={(message) => open(message.conversation_id, message.id)}
                            />
                        ) : (
                            <ul className="flex-1 overflow-y-auto">
                                {inbox.map((entry) => {
                                    const others = entry.participants.filter((p) => participantKey(p) !== key(me));
                                    const name = title(entry.conversation, entry.participants, me);
                                    const active = entry.conversation.id === openId;
                                    const notes = isNotesToSelf(entry.conversation, entry.participants);
                                    const muted = isMuted(entry.participant);
                                    const typingNames = typistsIn(entry.conversation.id).map(
                                        (who) =>
                                            others
                                                .find((p) => participantKey(p) === who)
                                                ?.details?.name?.split(' ')[0] ?? who,
                                    );
                                    const humans = others.filter((p) => !p.details?.bot);
                                    const onlineCount = humans.filter((p) =>
                                        isOnline(presence[participantKey(p)], now),
                                    ).length;
                                    const other = humans[0];
                                    return (
                                        <li key={entry.conversation.id}>
                                            <button
                                                type="button"
                                                onClick={() => open(entry.conversation.id)}
                                                className={`flex w-full items-center gap-3 px-4 py-3 text-left ${active ? 'bg-indigo-50' : 'hover:bg-slate-50'}`}
                                            >
                                                {entry.conversation.direct_key ? (
                                                    <Avatar
                                                        details={(notes ? entry.participants : others)[0]?.details}
                                                        online={
                                                            other
                                                                ? isOnline(presence[participantKey(other)], now)
                                                                : undefined
                                                        }
                                                    />
                                                ) : (
                                                    <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-slate-200 text-sm font-semibold text-slate-600">
                                                        #
                                                    </span>
                                                )}
                                                <span className="min-w-0 flex-1">
                                                    <span className="block truncate font-medium">
                                                        {name}
                                                        {entry.participant.pinned_at && <span title="Pinned"> 📌</span>}
                                                        {muted && <span title="Muted"> 🔕</span>}
                                                    </span>
                                                    {typingNames.length > 0 ? (
                                                        <span className="block truncate text-xs font-medium text-indigo-600">
                                                            {entry.conversation.direct_key
                                                                ? 'typing…'
                                                                : `${typingNames.join(', ')} ${typingNames.length === 1 ? 'is' : 'are'} typing…`}
                                                        </span>
                                                    ) : (
                                                        <span className="block truncate text-xs text-slate-500">
                                                            {entry.conversation.direct_key
                                                                ? other
                                                                    ? (lastSeen(presence[participantKey(other)], now) ??
                                                                      'Direct message')
                                                                    : notes
                                                                      ? 'Only you can see this'
                                                                      : 'Bot'
                                                                : `${entry.participant_count} members${onlineCount > 0 ? ` · ${onlineCount} online` : ''}`}
                                                        </span>
                                                    )}
                                                </span>
                                                {entry.unread_mention_count > 0 && (
                                                    <span
                                                        title="Mentions you"
                                                        className="rounded-full bg-amber-500 px-1.5 py-0.5 text-xs font-semibold text-white"
                                                    >
                                                        @
                                                    </span>
                                                )}
                                                {entry.unread_count > 0 && (
                                                    <span
                                                        className={`rounded-full px-2 py-0.5 text-xs font-semibold text-white ${
                                                            muted ? 'bg-slate-400' : 'bg-indigo-600'
                                                        }`}
                                                    >
                                                        {entry.unread_count > 99 ? '99+' : entry.unread_count}
                                                    </span>
                                                )}
                                            </button>
                                        </li>
                                    );
                                })}
                                {hasMore && (
                                    <li>
                                        <button
                                            type="button"
                                            onClick={() => void loadMore()}
                                            className="w-full px-4 py-3 text-sm font-medium text-indigo-600 hover:bg-slate-50"
                                        >
                                            Show more
                                        </button>
                                    </li>
                                )}
                            </ul>
                        )}
                        <footer className="flex items-center justify-between gap-2 border-t border-slate-200 px-4 py-1 text-xs text-slate-500">
                            <span className="whitespace-nowrap">Built with musonza-chat</span>
                            <LibraryLinks />
                        </footer>
                    </aside>
                    <main className={`min-w-0 flex-1 flex-col md:flex ${openId ? 'flex' : 'hidden'}`}>
                        {openId ? (
                            <ConversationPane
                                key={openId}
                                id={openId}
                                me={me}
                                people={addable}
                                focus={focus}
                                onBack={backToInbox}
                                onLeft={closeLeft}
                                onChanged={loadInbox}
                                onOpen={open}
                                placeOf={placeOf}
                                presence={presence}
                                presenceLoaded={presenceLoaded}
                                bot={bot}
                                onMessageBot={messageBot}
                                typists={typistsIn(openId)}
                                now={now}
                            />
                        ) : (
                            <div className="m-auto text-slate-500">Pick a conversation, or start a new one.</div>
                        )}
                    </main>
                </div>
            </div>
            {sharing && join_url && <PrivateLink url={join_url} other={other} onClose={() => setSharing(false)} />}
            {creating && (
                <NewConversation
                    me={me}
                    people={addable}
                    bot={bot}
                    onClose={() => setCreating(false)}
                    onStarted={started}
                />
            )}
        </>
    );
}

function TabButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: ReactNode }) {
    return (
        <button
            type="button"
            onClick={onClick}
            className={`flex items-center rounded-lg px-3 py-1 font-medium ${
                active ? 'bg-indigo-50 text-indigo-700' : 'text-slate-500 hover:bg-slate-100'
            }`}
        >
            {children}
        </button>
    );
}

function HitList({
    heading,
    empty,
    messages,
    names,
    detailsOf,
    placeOf,
    onPick,
}: {
    heading?: string;
    empty: string;
    messages: Message[];
    names: string[];
    detailsOf: (message: Message) => Details | null | undefined;
    placeOf: (conversationId: number) => string | undefined;
    onPick: (message: Message) => void;
}) {
    if (messages.length === 0) return <p className="p-4 text-sm text-slate-500">{empty}</p>;
    return (
        <div className="flex-1 overflow-y-auto">
            {heading && <p className="px-4 pt-3 text-xs font-medium text-slate-400 uppercase">{heading}</p>}
            <ul className="divide-y divide-slate-100">
                {messages.map((message) => (
                    <li key={message.id}>
                        <MessageHit
                            message={message}
                            details={detailsOf(message)}
                            place={placeOf(message.conversation_id)}
                            names={names}
                            onClick={() => onPick(message)}
                        />
                    </li>
                ))}
            </ul>
        </div>
    );
}
