import { Head, Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

interface Person {
    id: number;
    name: string;
    email: string;
}

interface Email {
    id: number;
    user_id: number;
    conversation_id: number;
    subject: string;
    body: string;
    created_at: string;
}

interface Props {
    me: { id: number; name: string };
    people: Person[];
    emails: Email[];
}

/**
 * The emails musonza-chat's unread notifications would send. Each person
 * gets one a minute after a message they haven't read, unless they muted the
 * conversation (then only for @mentions).
 */
export default function Mailbox({ me, people, emails }: Props) {
    const [who, setWho] = useState(me.id);
    const [openId, setOpenId] = useState<number | null>(null);

    // New emails arrive from the queue worker; check for them now and then.
    useEffect(() => {
        const timer = setInterval(() => router.reload({ only: ['emails'] }), 5000);
        return () => clearInterval(timer);
    }, []);

    const theirs = emails.filter((email) => email.user_id === who);
    const opened = theirs.find((email) => email.id === openId) ?? theirs[0];
    const person = people.find((p) => p.id === who);

    return (
        <>
            <Head title="Mailbox" />
            <div className="flex h-screen bg-slate-100 text-slate-900">
                <aside className="flex w-72 shrink-0 flex-col border-r border-slate-200 bg-white">
                    <header className="border-b border-slate-200 px-4 py-3">
                        <Link href="/chat" className="text-sm text-indigo-600 hover:underline">
                            ← Back to chat
                        </Link>
                        <h1 className="mt-2 font-semibold">Mailbox</h1>
                        <p className="mt-1 text-xs text-slate-500">
                            What each person would get by email about messages they haven't read. Nothing is sent: the
                            demo files the emails here instead.
                        </p>
                    </header>
                    <ul className="flex-1 overflow-y-auto py-2">
                        {people.map((p) => {
                            const count = emails.filter((email) => email.user_id === p.id).length;
                            return (
                                <li key={p.id}>
                                    <button
                                        type="button"
                                        onClick={() => {
                                            setWho(p.id);
                                            setOpenId(null);
                                        }}
                                        className={`flex w-full items-center justify-between px-4 py-2 text-left text-sm ${
                                            p.id === who ? 'bg-indigo-50 font-medium' : 'hover:bg-slate-50'
                                        }`}
                                    >
                                        <span>
                                            {p.name}
                                            {p.id === me.id && <span className="text-slate-400"> (you)</span>}
                                        </span>
                                        {count > 0 && (
                                            <span className="rounded-full bg-slate-200 px-2 text-xs">{count}</span>
                                        )}
                                    </button>
                                </li>
                            );
                        })}
                    </ul>
                </aside>
                <section className="flex w-96 shrink-0 flex-col border-r border-slate-200 bg-white">
                    <header className="border-b border-slate-200 px-4 py-3 text-sm">
                        <div className="font-medium">{person?.name}</div>
                        <div className="text-xs text-slate-500">{person?.email}</div>
                    </header>
                    {theirs.length === 0 ? (
                        <p className="p-4 text-sm text-slate-500">
                            No emails yet. Sign in as someone else in a private window, message {person?.name}, and
                            don't read it as them. About a minute later the email lands here.
                        </p>
                    ) : (
                        <ul className="flex-1 divide-y divide-slate-100 overflow-y-auto">
                            {theirs.map((email) => (
                                <li key={email.id}>
                                    <button
                                        type="button"
                                        onClick={() => setOpenId(email.id)}
                                        className={`block w-full px-4 py-3 text-left ${
                                            email.id === opened?.id ? 'bg-indigo-50' : 'hover:bg-slate-50'
                                        }`}
                                    >
                                        <span className="block truncate text-sm font-medium">{email.subject}</span>
                                        <span className="text-xs text-slate-500">
                                            {new Date(email.created_at).toLocaleString()}
                                        </span>
                                    </button>
                                </li>
                            ))}
                        </ul>
                    )}
                </section>
                <main className="min-w-0 flex-1 overflow-y-auto p-8">
                    {opened && (
                        <article className="mx-auto max-w-2xl rounded-2xl bg-white p-6 shadow-sm">
                            <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 border-b border-slate-200 pb-4 text-sm">
                                <dt className="text-slate-500">To</dt>
                                <dd>
                                    {person?.name} &lt;{person?.email}&gt;
                                </dd>
                                <dt className="text-slate-500">Subject</dt>
                                <dd className="font-medium">{opened.subject}</dd>
                            </dl>
                            <pre className="mt-4 font-sans text-sm whitespace-pre-wrap">
                                {opened.body.split(/(https?:\/\/\S+)/).map((part, index) =>
                                    index % 2 === 1 ? (
                                        <a key={index} href={part} className="text-indigo-600 underline">
                                            {part}
                                        </a>
                                    ) : (
                                        part
                                    ),
                                )}
                            </pre>
                        </article>
                    )}
                </main>
            </div>
        </>
    );
}
