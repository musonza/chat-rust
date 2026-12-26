import { Head, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import LibraryLinks from '../components/LibraryLinks';

interface Props {
    /** `sign_in` is where to post to become them. */
    users: { name: string; email: string; sign_in: string }[];
    /** Whether each visitor has their own copy of these people and their chats. */
    private: boolean;
    /** Whether this browser is in such a copy already. */
    joined: boolean;
}

export default function Login({ users, private: isPrivate, joined }: Props) {
    const { status } = usePage<{ status: string | null }>().props;
    const [signingIn, setSigningIn] = useState(false);
    const signIn = (url: string) =>
        router.post(url, {}, { onStart: () => setSigningIn(true), onFinish: () => setSigningIn(false) });

    return (
        <>
            <Head title="Sign in" />
            <div className="flex min-h-dvh items-center justify-center bg-slate-50 px-6 py-8">
                <main className="w-full max-w-md">
                    <h1 className="text-3xl font-semibold text-slate-900">musonza-chat demo</h1>
                    <p className="mt-2 text-slate-600">
                        A sample app built with musonza-chat, a crate that adds chat to Laravel for Rust apps.
                    </p>
                    <div className="mt-1 text-sm">
                        <LibraryLinks />
                    </div>
                    <p className="mt-3 text-slate-600">
                        {!isPrivate
                            ? 'Pick someone to be. Open a second browser (or a private window) as someone else to see messages, typing and read receipts arrive live.'
                            : joined
                              ? 'Pick someone to be in this copy of the demo. To see messages arrive live, be someone who isn’t open in the other window.'
                              : 'Pick someone to be. You get your own private copy of these chats, and a private link to chat with yourself as a second person.'}
                    </p>
                    {status && (
                        <p role="status" className="mt-4 rounded-xl bg-indigo-50 p-4 text-sm text-indigo-800">
                            {status}
                        </p>
                    )}
                    {isPrivate && !joined && (
                        <p className="mt-4 rounded-xl bg-indigo-50 p-4 text-sm text-indigo-800">
                            <strong className="font-semibold">Joining someone&apos;s chat?</strong> Open the link they
                            sent you. Signing in here starts a separate copy.
                        </p>
                    )}
                    <p className="mt-4 rounded-xl bg-amber-50 p-4 text-sm text-amber-800">
                        Demo only: there is no password, so anyone can be anyone. Don&apos;t copy this sign-in into a
                        real app.
                    </p>
                    <ul className="mt-8 space-y-2">
                        {users.map((user) => (
                            <li key={user.email}>
                                <button
                                    type="button"
                                    disabled={signingIn}
                                    onClick={() => signIn(user.sign_in)}
                                    className="flex w-full items-center justify-between rounded-xl border border-slate-200 bg-white px-4 py-3 text-left shadow-sm transition hover:border-indigo-300 hover:shadow disabled:opacity-60"
                                >
                                    <span>
                                        <span className="block font-medium text-slate-900">{user.name}</span>
                                        <span className="block text-sm text-slate-500">{user.email}</span>
                                    </span>
                                    <span className="text-sm font-medium text-indigo-600">Sign in →</span>
                                </button>
                            </li>
                        ))}
                    </ul>
                    {users.length === 0 && (
                        <p className="mt-8 rounded-xl bg-amber-50 p-4 text-sm text-amber-800">
                            No users yet. Run <code>laravel db:seed</code> first.
                        </p>
                    )}
                </main>
            </div>
        </>
    );
}
