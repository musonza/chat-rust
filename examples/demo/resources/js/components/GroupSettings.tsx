import { useState } from 'react';

import { api, type Conversation, participantKey, type Ref } from '../lib/api';
import Avatar from './Avatar';
import { SidePanel } from './ThreadPanel';

interface Props {
    base: string;
    conversation: Conversation;
    me: Ref;
    /** Everyone who could be added. */
    people: (Ref & { name: string })[];
    onChanged: (conversation: Conversation) => void;
    onLeft: () => void;
    onClose: () => void;
}

/**
 * Group settings. Admins rename the group, add and remove people, and make
 * others admins; everyone else sees who is in it and can leave. The demo
 * runs with `CHAT_MEMBER_REMOVAL=admins`, and the server checks every
 * change, so the controls only hide what would be refused anyway.
 */
export default function GroupSettings({ base, conversation, me, people, onChanged, onLeft, onClose }: Props) {
    const [name, setName] = useState(conversation.name ?? '');
    const [adding, setAdding] = useState<string[]>([]);
    const [error, setError] = useState<string | null>(null);
    const meKey = `${me.kind}:${me.id}`;
    const admin = conversation.participants.find((p) => participantKey(p) === meKey)?.role === 'admin';
    const memberKeys = new Set(conversation.participants.map(participantKey));
    const addable = people.filter((p) => !memberKeys.has(`${p.kind}:${p.id}`));

    const run = async (action: () => Promise<void>) => {
        try {
            setError(null);
            await action();
        } catch (e) {
            setError((e as Error).message);
        }
    };

    const reload = async () => onChanged(await api<Conversation>('GET', base));

    const rename = () =>
        run(async () => {
            onChanged(await api<Conversation>('PATCH', base, { name: name.trim() || null }));
        });

    const add = () =>
        run(async () => {
            onChanged(await api<Conversation>('POST', `${base}/participants`, { participant_ids: adding }));
            setAdding([]);
        });

    const remove = (id: string) =>
        run(async () => {
            await api('DELETE', `${base}/participants/${id}`);
            await reload();
        });

    const setRole = (id: string, role: 'admin' | 'member') =>
        run(async () => {
            await api('PUT', `${base}/participants/${id}/role`, { role });
            await reload();
        });

    const leave = () =>
        run(async () => {
            await api('DELETE', `${base}/participants/${me.id}`);
            onLeft();
        });

    return (
        <SidePanel title="Group settings" onClose={onClose}>
            <div className="flex-1 space-y-6 overflow-y-auto p-4 text-sm">
                <section>
                    <h4 className="mb-2 font-medium text-slate-700">Name</h4>
                    {admin ? (
                        <form
                            onSubmit={(e) => {
                                e.preventDefault();
                                void rename();
                            }}
                            className="flex gap-2"
                        >
                            <input
                                value={name}
                                onChange={(e) => setName(e.target.value)}
                                placeholder="Group name"
                                className="min-w-0 flex-1 rounded-lg border border-slate-300 px-3 py-1.5"
                            />
                            <button
                                type="submit"
                                disabled={name === (conversation.name ?? '')}
                                className="rounded-lg bg-indigo-600 px-3 py-1.5 font-medium text-white disabled:opacity-40"
                            >
                                Rename
                            </button>
                        </form>
                    ) : (
                        <p className="text-slate-500">
                            {conversation.name ?? 'No name'}. Only admins can rename the group.
                        </p>
                    )}
                </section>

                <section>
                    <h4 className="mb-2 font-medium text-slate-700">Members ({conversation.participants.length})</h4>
                    <ul className="space-y-1">
                        {conversation.participants.map((p) => {
                            const isMe = participantKey(p) === meKey;
                            const isUser = p.messageable_type === me.kind;
                            return (
                                <li
                                    key={p.id}
                                    className="flex items-center gap-2 rounded-lg px-1 py-1 hover:bg-slate-50"
                                >
                                    <Avatar details={p.details} size={8} />
                                    <span className="min-w-0 flex-1">
                                        <span className="block truncate font-medium">
                                            {p.details?.name ?? participantKey(p)}
                                            {isMe && <span className="font-normal text-slate-400"> (you)</span>}
                                        </span>
                                        <span className="text-xs text-slate-500">
                                            {p.role === 'admin' ? 'Admin' : p.details?.bot ? 'Bot' : 'Member'}
                                        </span>
                                    </span>
                                    {admin && !isMe && isUser && (
                                        <span className="flex gap-1">
                                            <button
                                                type="button"
                                                onClick={() =>
                                                    setRole(p.messageable_id, p.role === 'admin' ? 'member' : 'admin')
                                                }
                                                className="rounded px-1.5 py-0.5 text-xs text-slate-500 hover:bg-slate-200"
                                            >
                                                {p.role === 'admin' ? 'Remove admin' : 'Make admin'}
                                            </button>
                                            <button
                                                type="button"
                                                onClick={() => remove(p.messageable_id)}
                                                className="rounded px-1.5 py-0.5 text-xs text-rose-600 hover:bg-rose-50"
                                            >
                                                Remove
                                            </button>
                                        </span>
                                    )}
                                </li>
                            );
                        })}
                    </ul>
                </section>

                {admin && addable.length > 0 && (
                    <section>
                        <h4 className="mb-2 font-medium text-slate-700">Add people</h4>
                        <ul className="space-y-1">
                            {addable.map((person) => (
                                <li key={person.id}>
                                    <label className="flex cursor-pointer items-center gap-2 rounded-lg px-1 py-1 hover:bg-slate-50">
                                        <input
                                            type="checkbox"
                                            checked={adding.includes(person.id)}
                                            onChange={() =>
                                                setAdding((current) =>
                                                    current.includes(person.id)
                                                        ? current.filter((id) => id !== person.id)
                                                        : [...current, person.id],
                                                )
                                            }
                                        />
                                        {person.name}
                                    </label>
                                </li>
                            ))}
                        </ul>
                        <button
                            type="button"
                            disabled={adding.length === 0}
                            onClick={add}
                            className="mt-2 rounded-lg bg-indigo-600 px-3 py-1.5 font-medium text-white disabled:opacity-40"
                        >
                            Add
                        </button>
                    </section>
                )}

                {error && <p className="text-rose-600">{error}</p>}

                <button type="button" onClick={leave} className="font-medium text-rose-600 hover:underline">
                    Leave group
                </button>
            </div>
        </SidePanel>
    );
}
