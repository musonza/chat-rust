import { useEffect, useRef, useState } from 'react';

interface Props {
    /** Opens this visitor's copy of the demo in another browser. */
    url: string;
    onClose: () => void;
}

/** The link that lets a visitor be a second person in their own copy of the demo. */
export default function TryAsSomeoneElse({ url, onClose }: Props) {
    const dialog = useRef<HTMLDialogElement>(null);
    const link = useRef<HTMLInputElement>(null);
    const [copied, setCopied] = useState(false);

    useEffect(() => {
        dialog.current?.showModal();
    }, []);

    const copy = async () => {
        link.current?.select();
        try {
            await navigator.clipboard.writeText(url);
            setCopied(true);
        } catch {
            // Refused by the browser: the link is selected, ready to copy by hand.
        }
    };

    return (
        <dialog
            ref={dialog}
            aria-labelledby="try-as-title"
            onClose={onClose}
            onClick={(e) => {
                // The backdrop counts as the dialog itself.
                if (e.target === e.currentTarget) onClose();
            }}
            className="m-auto w-[calc(100%-2rem)] max-w-md rounded-2xl bg-white text-slate-900 shadow-xl backdrop:bg-slate-900/30"
        >
            <div className="p-5">
                <h2 id="try-as-title" className="text-lg font-semibold">
                    Try it as someone else
                </h2>
                <p className="mt-1 text-sm text-slate-600">
                    Open this link in a private window, another browser or your phone, and pick someone else. Messages,
                    typing and read receipts then show up live in both.
                </p>
                <div className="mt-4 flex gap-2">
                    <input
                        ref={link}
                        readOnly
                        value={url}
                        aria-label="Link to your copy of the demo"
                        onFocus={(e) => e.target.select()}
                        className="min-w-0 flex-1 rounded-lg border border-slate-300 bg-slate-50 px-3 py-2 text-sm"
                    />
                    <button
                        type="button"
                        onClick={() => void copy()}
                        className="shrink-0 rounded-lg bg-indigo-600 px-3 py-2 text-sm font-medium text-white hover:bg-indigo-500"
                    >
                        {copied ? 'Copied' : 'Copy link'}
                    </button>
                </div>
                <p className="mt-3 text-xs text-slate-500">
                    These chats are your own copy, which other visitors don&apos;t see. Anyone you give the link to can
                    join it, until the demo starts fresh at 04:00 UTC.
                </p>
                <div className="mt-4 flex justify-end">
                    <button
                        type="button"
                        onClick={onClose}
                        className="rounded-lg px-3 py-2 text-sm text-slate-500 hover:bg-slate-100"
                    >
                        Close
                    </button>
                </div>
            </div>
        </dialog>
    );
}
