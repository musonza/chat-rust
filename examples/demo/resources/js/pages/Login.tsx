import { Head, router } from '@inertiajs/react';

interface Props {
    users: { id: number; name: string; email: string }[];
}

export default function Login({ users }: Props) {
    return (
        <>
            <Head title="Sign in" />
            <div className="flex min-h-dvh items-center justify-center bg-slate-50 px-6 py-8">
                <main className="w-full max-w-md">
                    <h1 className="text-3xl font-semibold text-slate-900">musonza-chat demo</h1>
                    <p className="mt-2 text-slate-600">
                        Pick someone to be. Open a second browser (or a private window) as someone else to see messages,
                        typing and read receipts arrive live.
                    </p>
                    <p className="mt-4 rounded-xl bg-amber-50 p-4 text-sm text-amber-800">
                        Demo only: there is no password, so anyone can be anyone. Don&apos;t copy this sign-in into a
                        real app.
                    </p>
                    <ul className="mt-8 space-y-2">
                        {users.map((user) => (
                            <li key={user.id}>
                                <button
                                    type="button"
                                    onClick={() => router.post(`/login/${user.id}`)}
                                    className="flex w-full items-center justify-between rounded-xl border border-slate-200 bg-white px-4 py-3 text-left shadow-sm transition hover:border-indigo-300 hover:shadow"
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
