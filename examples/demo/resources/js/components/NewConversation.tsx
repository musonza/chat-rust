import { useState } from 'react';

import { api, chat, key, type Ref } from '../lib/api';
import PersonOption from './PersonOption';

interface Props {
    me: Ref;
    /** Everyone to pick from, `bot` included. */
    people: (Ref & { name: string })[];
    bot: Ref & { name: string };
    onClose: () => void;
    onStarted: (id: number) => void;
}

export default function NewConversation({ me, people, bot, onClose, onStarted }: Props) {
    const [picked, setPicked] = useState<Ref[]>([]);
    const [name, setName] = useState('');
    const [error, setError] = useState<string | null>(null);

    const start = async (picked: Ref[]) => {
        try {
            const direct = picked.length === 1;
            const conversation = await api<{ id: number }>('POST', chat('/conversations'), {
                participant_ids: picked.map(({ kind, id }) => ({ kind, id })),
                direct,
                name: direct ? undefined : name || undefined,
            });
            onStarted(conversation.id);
        } catch (e) {
            setError((e as Error).message);
        }
    };

    return (
        <div
            className="fixed inset-0 z-30 flex items-center justify-center bg-slate-900/30 p-4 sm:p-6"
            onClick={onClose}
        >
            <div
                className="max-h-full w-full max-w-sm overflow-y-auto rounded-2xl bg-white p-5 shadow-xl"
                onClick={(e) => e.stopPropagation()}
            >
                <h2 className="text-lg font-semibold">New conversation</h2>
                <p className="mt-1 text-sm text-slate-500">One person starts a direct message; more start a group.</p>
                <ul className="mt-4 space-y-1">
                    {people.map((person) => (
                        <PersonOption key={key(person)} person={person} picked={picked} onChange={setPicked} />
                    ))}
                </ul>
                {picked.length > 1 && (
                    <input
                        value={name}
                        onChange={(e) => setName(e.target.value)}
                        placeholder="Group name (optional)"
                        className="mt-3 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm"
                    />
                )}
                {error && <p className="mt-3 text-sm text-rose-600">{error}</p>}
                <div className="mt-5 flex items-center justify-between">
                    <div className="flex flex-col items-start gap-1">
                        <button
                            type="button"
                            onClick={() => start([bot])}
                            className="text-sm font-medium text-indigo-600 hover:underline"
                        >
                            Chat with {bot.name} ✦
                        </button>
                        <button
                            type="button"
                            onClick={() => start([me])}
                            className="text-sm font-medium text-indigo-600 hover:underline"
                        >
                            Notes to self
                        </button>
                    </div>
                    <button
                        type="button"
                        disabled={picked.length === 0}
                        onClick={() => start(picked)}
                        className="rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white disabled:opacity-40"
                    >
                        Start
                    </button>
                </div>
            </div>
        </div>
    );
}
