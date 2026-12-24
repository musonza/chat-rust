import { useEffect, useRef, useState } from 'react';

interface Props {
    /** Opens this visitor's copy of the demo in another browser. */
    url: string;
    /** Who to suggest being there: anyone but the person signed in here. */
    other: string;
    onClose: () => void;
}

/** The link that lets a visitor be a second person in their own copy of the demo. */
export default function PrivateLink({ url, other, onClose }: Props) {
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

    const share = async () => {
        try {
            await navigator.share({ title: 'Chat with me in the musonza-chat demo', url });
        } catch {
            // Closed without sharing, or refused: the link can still be copied.
        }
    };

    return (
        <dialog
            ref={dialog}
            aria-labelledby="private-link-title"
            onClose={onClose}
            onClick={(e) => {
                // The backdrop counts as the dialog itself.
                if (e.target === e.currentTarget) onClose();
            }}
            className="m-auto w-[calc(100%-2rem)] max-w-md rounded-2xl bg-white text-slate-900 shadow-xl backdrop:bg-slate-900/30"
        >
            <div className="p-5">
                <h2 id="private-link-title" className="text-lg font-semibold">
                    Your private link
                </h2>
                <p className="mt-1 text-sm text-slate-600">
                    Open it in an incognito (private) window, another browser or another device, and sign in as {other}.
                    Or send it to a friend. Messages then show up live on both sides.
                </p>
                <div className="mt-4 flex flex-wrap gap-2">
                    <input
                        ref={link}
                        readOnly
                        value={url}
                        aria-label="Link to your copy of the demo"
                        onFocus={(e) => e.target.select()}
                        className="min-w-0 basis-full rounded-lg border border-slate-300 bg-slate-50 px-3 py-2 text-sm"
                    />
                    <button
                        type="button"
                        onClick={() => void copy()}
                        className="flex-1 rounded-lg bg-indigo-600 px-3 py-2 text-sm font-medium text-white hover:bg-indigo-500"
                    >
                        {copied ? 'Copied' : 'Copy link'}
                    </button>
                    {typeof navigator.share === 'function' && (
                        <button
                            type="button"
                            onClick={() => void share()}
                            className="flex-1 rounded-lg border border-slate-300 px-3 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50"
                        >
                            Share
                        </button>
                    )}
                </div>
                <p className="mt-4 rounded-lg bg-amber-50 p-3 text-sm text-amber-800">
                    Use this link, not the demo&apos;s normal address, which starts a separate copy where your messages
                    don&apos;t show up.
                </p>
                <p className="mt-3 text-xs text-slate-500">
                    Only people with the link can see these chats. It works until the demo starts fresh at 04:00 UTC.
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
