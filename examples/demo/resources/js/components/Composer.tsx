import { usePage } from '@inertiajs/react';
import { forwardRef, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { type Details, fileSize, type Ref } from '../lib/api';
import Avatar from './Avatar';

/** Someone who can be @mentioned. Bots are mentioned by handle, not id. */
export interface Mentionable {
    ref: Ref;
    /** What follows the @: a first name, or a bot's handle. */
    handle: string;
    details: Details | null;
}

export interface ComposerHandle {
    addFiles: (files: File[]) => void;
    focus: () => void;
}

interface Props {
    placeholder: string;
    people: Mentionable[];
    /** Resolves once sent; throw to keep the draft. */
    onSend: (body: string, files: File[], mentions: Ref[]) => Promise<void>;
    onTyping?: (typing: boolean) => void;
    autoFocus?: boolean;
}

const MAX_FILES = 10;

const Composer = forwardRef<ComposerHandle, Props>(function Composer(
    { placeholder, people, onSend, onTyping, autoFocus },
    ref,
) {
    const [draft, setDraft] = useState('');
    const [files, setFiles] = useState<File[]>([]);
    const [sending, setSending] = useState(false);
    const [query, setQuery] = useState<string | null>(null);
    const [choice, setChoice] = useState(0);
    const input = useRef<HTMLInputElement>(null);
    const picker = useRef<HTMLInputElement>(null);
    const caretAfterPick = useRef<number | null>(null);
    const { public_demo: publicDemo } = usePage<{ public_demo: boolean }>().props;

    // Put the caret after a picked @name before the next keystroke lands.
    useLayoutEffect(() => {
        if (caretAfterPick.current === null) return;
        input.current?.setSelectionRange(caretAfterPick.current, caretAfterPick.current);
        caretAfterPick.current = null;
    }, [draft]);

    const addFiles = (more: File[]) => setFiles((current) => [...current, ...more].slice(0, MAX_FILES));

    useImperativeHandle(ref, () => ({ addFiles, focus: () => input.current?.focus() }));

    // Image previews, revoked when the files change.
    const previews = useMemo(
        () => files.map((file) => (file.type.startsWith('image/') ? URL.createObjectURL(file) : null)),
        [files],
    );
    useEffect(() => () => previews.forEach((url) => url && URL.revokeObjectURL(url)), [previews]);

    const matches =
        query === null ? [] : people.filter((p) => p.handle.toLowerCase().startsWith(query.toLowerCase())).slice(0, 6);

    const onChange = (value: string, caret: number) => {
        setDraft(value);
        if (value) onTyping?.(true);
        const typed = value.slice(0, caret).match(/(?:^|\s)@(\w*)$/);
        setQuery(typed ? typed[1] : null);
        setChoice(0);
    };

    const pick = (person: Mentionable) => {
        const el = input.current;
        const caret = el?.selectionStart ?? draft.length;
        const before = draft.slice(0, caret).replace(/@(\w*)$/, `@${person.handle} `);
        const next = before + draft.slice(caret);
        caretAfterPick.current = before.length;
        setDraft(next);
        setQuery(null);
        el?.focus();
    };

    const send = async () => {
        const body = draft.trim();
        if ((!body && files.length === 0) || sending) return;
        // Only people whose @name is still in the text count as mentioned.
        const mentions = people
            .filter((p) => new RegExp(`(^|\\s)@${p.handle}(?![\\w])`, 'i').test(body))
            .map((p) => p.ref);
        setSending(true);
        try {
            await onSend(body, files, mentions);
            setDraft('');
            setFiles([]);
            onTyping?.(false);
        } finally {
            setSending(false);
        }
    };

    return (
        <div className="relative">
            {matches.length > 0 && (
                <ul className="absolute bottom-full left-0 mb-2 w-64 overflow-hidden rounded-xl border border-slate-200 bg-white py-1 shadow-lg">
                    {matches.map((person, index) => (
                        <li key={`${person.ref.kind}:${person.ref.id}`}>
                            <button
                                type="button"
                                onMouseDown={(e) => {
                                    e.preventDefault();
                                    pick(person);
                                }}
                                className={`flex w-full items-center gap-2 px-3 py-1.5 text-left text-sm ${
                                    index === choice ? 'bg-indigo-50' : ''
                                }`}
                            >
                                <Avatar details={person.details} size={6} />
                                <span className="font-medium">{person.details?.name ?? person.handle}</span>
                                <span className="text-slate-400">@{person.handle}</span>
                            </button>
                        </li>
                    ))}
                </ul>
            )}
            {files.length > 0 && (
                <div className="mb-2 flex flex-wrap gap-2">
                    {files.map((file, index) => (
                        <div
                            key={`${file.name}-${index}`}
                            className="relative flex items-center gap-2 rounded-lg border border-slate-200 bg-slate-50 p-1 pr-6 text-xs"
                        >
                            {previews[index] ? (
                                <img
                                    src={previews[index]!}
                                    alt={file.name}
                                    className="h-12 w-12 rounded object-cover"
                                />
                            ) : (
                                <span className="px-1 text-lg">📄</span>
                            )}
                            <span className="max-w-32">
                                <span className="block truncate font-medium">{file.name}</span>
                                <span className="text-slate-500">{fileSize(file.size)}</span>
                            </span>
                            <button
                                type="button"
                                aria-label={`Remove ${file.name}`}
                                onClick={() => setFiles((current) => current.filter((_, i) => i !== index))}
                                className="absolute top-0.5 right-1 text-slate-400 hover:text-slate-700"
                            >
                                ×
                            </button>
                        </div>
                    ))}
                    {publicDemo && (
                        <p className="basis-full text-xs text-slate-500">
                            Public demo: these files stay on your device. Everyone sees a placeholder instead.
                        </p>
                    )}
                </div>
            )}
            <form
                onSubmit={(e) => {
                    e.preventDefault();
                    void send();
                }}
                className="flex gap-2"
            >
                <button
                    type="button"
                    title="Attach files (or drop them here)"
                    onClick={() => picker.current?.click()}
                    className="rounded-xl border border-slate-300 px-3 text-lg text-slate-500 hover:bg-slate-50"
                >
                    📎
                </button>
                <input
                    ref={picker}
                    type="file"
                    multiple
                    hidden
                    onChange={(e) => {
                        addFiles(Array.from(e.target.files ?? []));
                        e.target.value = '';
                    }}
                />
                <input
                    ref={input}
                    autoFocus={autoFocus}
                    value={draft}
                    onChange={(e) => onChange(e.target.value, e.target.selectionStart ?? e.target.value.length)}
                    onPaste={(e) => {
                        const pasted = Array.from(e.clipboardData.files);
                        if (pasted.length) {
                            e.preventDefault();
                            addFiles(pasted);
                        }
                    }}
                    onKeyDown={(e) => {
                        if (matches.length === 0) return;
                        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                            e.preventDefault();
                            const step = e.key === 'ArrowDown' ? 1 : -1;
                            setChoice((c) => (c + step + matches.length) % matches.length);
                        } else if (e.key === 'Enter' || e.key === 'Tab') {
                            e.preventDefault();
                            pick(matches[choice]);
                        } else if (e.key === 'Escape') {
                            setQuery(null);
                        }
                    }}
                    placeholder={placeholder}
                    className="min-w-0 flex-1 rounded-xl border border-slate-300 px-4 py-2 text-sm text-ellipsis focus:border-indigo-400 focus:outline-none"
                />
                <button
                    type="submit"
                    disabled={sending}
                    // Keeps the focus, and so a phone's keyboard, in the field.
                    onMouseDown={(e) => e.preventDefault()}
                    className="rounded-xl bg-indigo-600 px-4 py-2 text-sm font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
                >
                    Send
                </button>
            </form>
        </div>
    );
});

export default Composer;
