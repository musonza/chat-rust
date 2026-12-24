import { type ReactNode, useEffect, useMemo, useState } from 'react';

import { api, type Details, type Message, type Ref, senderKey } from '../lib/api';
import { isTouch } from '../lib/screen';
import Composer, { type Mentionable } from './Composer';
import MessageItem, { type MessageActions } from './MessageItem';

interface Props {
    base: string;
    root: Message;
    /** The conversation's loaded messages, so new replies show up live. */
    timeline: Message[];
    meKey: string;
    people: Mentionable[];
    detailsByKey: Record<string, Details | null>;
    nameOf: (senderType: string, senderId: string) => string;
    mentionNames: string[];
    actions: MessageActions;
    send: (body: string, files: File[], mentions: Ref[], replyTo: number) => Promise<void>;
    onClose: () => void;
}

/** A message and its replies, beside the conversation. */
export default function ThreadPanel({
    base,
    root,
    timeline,
    meKey,
    people,
    detailsByKey,
    nameOf,
    mentionNames,
    actions,
    send,
    onClose,
}: Props) {
    const [fetched, setFetched] = useState<Message[]>([]);

    useEffect(() => {
        void api<Message[]>('GET', `${base}/messages/${root.id}/replies?limit=100`).then((page) =>
            setFetched([...page].reverse()),
        );
    }, [base, root.id]);

    // The timeline's copy wins: it has the latest edits and reactions.
    const replies = useMemo(() => {
        const byId = new Map<number, Message>();
        fetched.forEach((m) => byId.set(m.id, m));
        timeline.filter((m) => m.reply_to_id === root.id).forEach((m) => byId.set(m.id, m));
        return [...byId.values()].sort((a, b) => a.id - b.id);
    }, [fetched, timeline, root.id]);

    const threadActions: MessageActions = { ...actions, reply: undefined, jumpTo: undefined };

    const item = (message: Message, grouped: boolean) => (
        <MessageItem
            key={message.id}
            message={message}
            mine={senderKey(message) === meKey}
            grouped={grouped}
            details={message.sender_details ?? detailsByKey[senderKey(message)]}
            nameOf={nameOf}
            mentionNames={mentionNames}
            actions={threadActions}
            quote={false}
        />
    );

    return (
        <SidePanel title="Thread" onClose={onClose}>
            <div className="flex-1 space-y-1 overflow-y-auto overscroll-contain px-4 py-3">
                {item(root, false)}
                <div className="my-3 flex items-center gap-2 text-xs text-slate-400">
                    <span className="h-px flex-1 bg-slate-200" />
                    {replies.length} {replies.length === 1 ? 'reply' : 'replies'}
                    <span className="h-px flex-1 bg-slate-200" />
                </div>
                {replies.map((reply, index) =>
                    item(reply, index > 0 && senderKey(replies[index - 1]) === senderKey(reply)),
                )}
            </div>
            <div className="border-t border-slate-200 p-3">
                <Composer
                    autoFocus={!isTouch()}
                    placeholder="Reply…"
                    people={people}
                    onSend={(body, files, mentions) => send(body, files, mentions, root.id)}
                />
            </div>
        </SidePanel>
    );
}

export function SidePanel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
    return (
        <aside className="absolute inset-0 z-20 flex flex-col border-slate-200 bg-white lg:static lg:w-96 lg:shrink-0 lg:border-l">
            <header className="flex items-center justify-between border-b border-slate-200 px-4 py-3">
                <h3 className="font-semibold">{title}</h3>
                <button
                    type="button"
                    aria-label="Close"
                    onClick={onClose}
                    className="rounded px-2 text-lg pointer-coarse:px-4 pointer-coarse:py-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
                >
                    ×
                </button>
            </header>
            {children}
        </aside>
    );
}
