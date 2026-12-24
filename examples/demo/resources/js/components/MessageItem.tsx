import { useState } from 'react';

import { type Details, type Message, summary, timeOf } from '../lib/api';
import ActionSheet, { type SheetAction } from './ActionSheet';
import Avatar from './Avatar';
import MessageBody from './MessageBody';

const QUICK_REACTIONS = ['👍', '❤️', '😂', '🎉', '😮'];

export interface MessageActions {
    react: (message: Message, reaction: string) => void;
    reply?: (message: Message) => void;
    pin: (message: Message) => void;
    /** Copy the message to my notes. Left out in the notes themselves. */
    save?: (message: Message) => void;
    edit: (message: Message, body: string) => Promise<void>;
    unsend: (message: Message) => void;
    deleteForMe: (message: Message) => void;
    /** Jump to the message a reply quotes. */
    jumpTo?: (messageId: number) => void;
}

/** Where a message in my notes was saved from. */
export interface SavedLabel {
    sender: string;
    /** The original's conversation, when it is still in my inbox. */
    place?: string;
    open?: () => void;
}

interface Props {
    message: Message;
    mine: boolean;
    /** Same sender as the message above: no avatar or name. */
    grouped: boolean;
    details: Details | null | undefined;
    /** Who a reply quotes, by sender key. */
    nameOf: (senderType: string, senderId: string) => string;
    mentionNames: string[];
    actions: MessageActions;
    highlighted?: boolean;
    seenBy?: string[];
    /** Show the quoted message a reply answers. Off inside a thread. */
    quote?: boolean;
    saved?: SavedLabel;
}

export default function MessageItem({
    message,
    mine,
    grouped,
    details,
    nameOf,
    mentionNames,
    actions,
    highlighted,
    seenBy,
    quote = true,
    saved,
}: Props) {
    const [editing, setEditing] = useState<string | null>(null);
    const [sheet, setSheet] = useState(false);
    const unsent = Boolean(message.unsent_at);
    const replies = message.reply_count ?? 0;

    const saveEdit = async () => {
        if (editing === null) return;
        await actions.edit(message, editing);
        setEditing(null);
    };

    const choices: (SheetAction & { title?: string })[] = [
        ...(actions.reply ? [{ label: 'Reply', onClick: () => actions.reply!(message) }] : []),
        { label: message.pinned ? 'Unpin' : 'Pin', onClick: () => actions.pin(message) },
        ...(actions.save
            ? [{ label: 'Save', title: 'Copy to your notes', onClick: () => actions.save!(message) }]
            : []),
        ...(mine && message.body ? [{ label: 'Edit', onClick: () => setEditing(message.body) }] : []),
        ...(mine ? [{ label: 'Unsend', onClick: () => actions.unsend(message), danger: true }] : []),
        { label: 'Delete for me', onClick: () => actions.deleteForMe(message), danger: true },
    ];

    // A sheet has no tooltips, but room for the longer text.
    const sheetChoices = choices.map((choice) => ({ ...choice, label: choice.title ?? choice.label }));

    return (
        <div
            id={`message-${message.id}`}
            className={`group flex gap-2 rounded-xl transition-colors duration-700 ${mine ? 'flex-row-reverse' : ''} ${
                grouped ? '' : 'pt-3'
            } ${highlighted ? 'bg-amber-100' : ''}`}
        >
            <div className={`w-8 shrink-0 ${mine ? 'hidden md:block' : ''}`}>
                {!grouped && !mine && <Avatar details={details} size={8} />}
            </div>
            <div
                className={`relative flex max-w-[80%] md:max-w-[70%] min-w-0 flex-col ${mine ? 'items-end' : 'items-start'}`}
            >
                {!grouped && !mine && (
                    <span className="mb-0.5 text-xs font-medium text-slate-500">
                        {details?.name}
                        {details?.bot && <span className="ml-1 rounded bg-indigo-100 px-1 text-indigo-700">bot</span>}
                    </span>
                )}
                {quote && message.reply_to && (
                    <button
                        type="button"
                        onClick={() => actions.jumpTo?.(message.reply_to!.id)}
                        className="mb-1 max-w-full truncate rounded-lg border-l-4 border-indigo-300 bg-slate-50 px-2 py-1 text-left text-xs text-slate-500 hover:bg-slate-100"
                    >
                        ↪ {nameOf(message.reply_to.sender_type, message.reply_to.sender_id)}:{' '}
                        {message.reply_to.unsent_at
                            ? 'Unsent message'
                            : message.reply_to.body ||
                              `📎 ${message.reply_to.attachment_count} file${message.reply_to.attachment_count === 1 ? '' : 's'}`}
                    </button>
                )}
                {editing !== null ? (
                    <div className="flex w-80 max-w-full flex-col gap-1">
                        <textarea
                            autoFocus
                            value={editing}
                            onChange={(e) => setEditing(e.target.value)}
                            onKeyDown={(e) => {
                                if (e.key === 'Enter' && !e.shiftKey) {
                                    e.preventDefault();
                                    void saveEdit();
                                }
                                if (e.key === 'Escape') setEditing(null);
                            }}
                            className="rounded-xl border border-indigo-300 px-3 py-2 text-sm"
                        />
                        <span className="text-xs text-slate-400 max-md:hidden pointer-coarse:hidden">
                            Enter to save, Esc to cancel
                        </span>
                        <span className="flex justify-end gap-1 text-sm font-medium md:pointer-fine:hidden">
                            <button
                                type="button"
                                onClick={() => setEditing(null)}
                                className="rounded-lg px-3 py-2 text-slate-500"
                            >
                                Cancel
                            </button>
                            <button
                                type="button"
                                onClick={() => void saveEdit()}
                                className="rounded-lg bg-indigo-600 px-3 py-2 text-white"
                            >
                                Save
                            </button>
                        </span>
                    </div>
                ) : unsent ? (
                    <div className="rounded-2xl border border-dashed border-slate-300 px-3 py-2 text-sm text-slate-400 italic">
                        {mine ? 'You unsent a message' : 'This message was unsent'}
                    </div>
                ) : (
                    <div
                        className={`rounded-2xl max-w-full px-3 py-2 text-sm wrap-anywhere whitespace-pre-wrap ${
                            mine ? 'bg-indigo-600 text-white' : 'bg-white text-slate-900 shadow-sm'
                        }`}
                    >
                        <MessageBody message={message} names={mentionNames} mine={mine} />
                    </div>
                )}
                {(message.reactions?.length ?? 0) > 0 && (
                    <div className="mt-1 flex flex-wrap gap-1">
                        {message.reactions!.map((r) => (
                            <button
                                type="button"
                                key={r.reaction}
                                onClick={() => actions.react(message, r.reaction)}
                                className={`rounded-full border px-2 text-xs pointer-coarse:py-1 ${
                                    r.reacted ? 'border-indigo-300 bg-indigo-50' : 'border-slate-200 bg-white'
                                }`}
                            >
                                {r.reaction} {r.count}
                            </button>
                        ))}
                    </div>
                )}
                {saved && !unsent && (
                    <button
                        type="button"
                        disabled={!saved.open}
                        title={saved.open && 'Go to the original'}
                        onClick={saved.open}
                        className="mt-1 max-w-full truncate text-xs text-slate-500 enabled:hover:text-indigo-600 enabled:hover:underline"
                    >
                        🔖 Saved from {saved.sender}
                        {saved.place && saved.place !== saved.sender && ` · ${saved.place}`}
                    </button>
                )}
                <span className="mt-0.5 text-[11px] text-slate-400">
                    {message.pinned && !unsent && <span title="Pinned">📌 </span>}
                    {timeOf(message.created_at)}
                    {message.edited_at && !unsent && ' · edited'}
                    {seenBy && seenBy.length > 0 && <> · Seen by {seenBy.join(', ')}</>}
                </span>
                {replies > 0 && actions.reply && (
                    <button
                        type="button"
                        onClick={() => actions.reply!(message)}
                        className="mt-0.5 text-xs font-medium text-indigo-600 hover:underline"
                    >
                        {replies} {replies === 1 ? 'reply' : 'replies'} →
                    </button>
                )}
                {!unsent && editing === null && (
                    <div
                        className={`invisible absolute -top-4 z-10 hidden items-center md:flex whitespace-nowrap gap-0.5 rounded-lg border border-slate-200 bg-white p-0.5 shadow-sm group-hover:visible ${
                            mine ? 'right-0' : 'left-0'
                        }`}
                    >
                        {QUICK_REACTIONS.map((r) => (
                            <button
                                type="button"
                                key={r}
                                onClick={() => actions.react(message, r)}
                                className="rounded px-1 hover:bg-slate-200"
                            >
                                {r}
                            </button>
                        ))}
                        {choices.map(({ label, title, onClick }) => (
                            <Action key={label} label={label} title={title} onClick={onClick} />
                        ))}
                    </div>
                )}
            </div>
            {!unsent && editing === null && (
                <button
                    type="button"
                    aria-label="Message actions"
                    aria-haspopup="dialog"
                    onClick={() => setSheet(true)}
                    className="h-9 w-9 shrink-0 self-center rounded-full text-lg text-slate-400 active:bg-slate-200 md:pointer-fine:hidden"
                >
                    ⋯
                </button>
            )}
            {sheet && (
                <ActionSheet title="Message actions" actions={sheetChoices} onClose={() => setSheet(false)}>
                    <div className="flex justify-between px-2 pb-1">
                        {QUICK_REACTIONS.map((r) => (
                            <button
                                type="button"
                                key={r}
                                aria-label={`React with ${r}`}
                                onClick={() => {
                                    setSheet(false);
                                    actions.react(message, r);
                                }}
                                className="h-12 w-12 rounded-full text-2xl active:bg-slate-100"
                            >
                                {r}
                            </button>
                        ))}
                    </div>
                </ActionSheet>
            )}
        </div>
    );
}

function Action({ label, title, onClick }: { label: string; title?: string; onClick: () => void }) {
    return (
        <button
            type="button"
            title={title}
            onClick={onClick}
            className="rounded px-1.5 text-xs text-slate-500 hover:bg-slate-200"
        >
            {label}
        </button>
    );
}

/** A compact, clickable message row, for search results, mentions and pins. */
export function MessageHit({
    message,
    details,
    place,
    names,
    onClick,
}: {
    message: Message;
    details: Details | null | undefined;
    /** Where the message is, such as the conversation's name. */
    place?: string;
    names: string[];
    onClick: () => void;
}) {
    return (
        <button type="button" onClick={onClick} className="flex w-full gap-3 px-4 py-3 text-left hover:bg-slate-50">
            <Avatar details={details} size={8} />
            <span className="min-w-0 flex-1">
                <span className="flex items-baseline justify-between gap-2 text-xs text-slate-500">
                    <span className="truncate">
                        <span className="font-medium text-slate-700">{details?.name ?? 'Someone'}</span>
                        {place && <> in {place}</>}
                    </span>
                    <span className="shrink-0">{timeOf(message.created_at)}</span>
                </span>
                <span className="mt-0.5 line-clamp-2 text-sm text-slate-800">
                    {message.body ? <HitText text={message.body} names={names} /> : summary(message)}
                </span>
            </span>
        </button>
    );
}

function HitText({ text, names }: { text: string; names: string[] }) {
    if (names.length === 0) return <>{text}</>;
    const pattern = new RegExp(`(${names.map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})`, 'gi');
    return (
        <>
            {text.split(pattern).map((part, index) =>
                index % 2 === 1 ? (
                    <mark key={index} className="rounded bg-amber-100 px-0.5 text-amber-900">
                        {part}
                    </mark>
                ) : (
                    part
                ),
            )}
        </>
    );
}
