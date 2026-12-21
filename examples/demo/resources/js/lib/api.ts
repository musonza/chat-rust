import { echo } from '@laravel/echo-react';

// ------------------------------------------------------------------ types

export interface Ref {
    kind: string;
    id: number;
}

export interface Details {
    name: string;
    initials: string;
    color: string;
    bot: boolean;
}

export interface Participant {
    id: number;
    conversation_id: number;
    messageable_type: string;
    messageable_id: number;
    role: string;
    last_read_message_id: number | null;
    details: Details | null;
}

export interface Conversation {
    id: number;
    name: string | null;
    direct_key: string | null;
    last_message_id: number | null;
    last_message_at: string | null;
    participants: Participant[];
    unread_count: number;
}

export interface InboxEntry {
    conversation: Omit<Conversation, 'participants' | 'unread_count'>;
    unread_count: number;
    participants: Participant[];
}

export interface Reaction {
    reaction: string;
    count: number;
    reacted: boolean;
}

export interface Message {
    id: number;
    conversation_id: number;
    sender_type: string;
    sender_id: number;
    type: string;
    body: string;
    data: unknown;
    edited_at: string | null;
    unsent_at: string | null;
    created_at: string;
    sender_details?: Details | null;
    reactions?: Reaction[];
}

// ------------------------------------------------------------------ helpers

export const key = (ref: Ref) => `${ref.kind}:${ref.id}`;
export const participantKey = (p: Participant) => `${p.messageable_type}:${p.messageable_id}`;
export const senderKey = (m: Message) => `${m.sender_type}:${m.sender_id}`;

/** The session's CSRF token, which the framework keeps in this cookie. */
export function xsrfToken(): string {
    const match = document.cookie.match(/(?:^|; )XSRF-TOKEN=([^;]*)/);
    return match ? decodeURIComponent(match[1]) : '';
}

/**
 * Calls the package's JSON routes. The `X-Socket-ID` header keeps this
 * tab out of the broadcast its own change causes, since it already has the
 * response.
 */
export async function api<T = unknown>(method: string, path: string, body?: unknown): Promise<T> {
    const headers: Record<string, string> = {
        Accept: 'application/json',
        'X-XSRF-TOKEN': xsrfToken(),
    };
    const socket = echo().socketId();
    if (socket) headers['X-Socket-ID'] = socket;
    if (body !== undefined) headers['Content-Type'] = 'application/json';

    const response = await fetch(path, {
        method,
        credentials: 'same-origin',
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
    });

    if (!response.ok) {
        const error = await response.json().catch(() => ({}));
        throw new Error(error.message ?? `${method} ${path} failed (${response.status})`);
    }

    return response.status === 204 ? (undefined as T) : ((await response.json()) as T);
}

export const chat = (path: string) => `/api/chat${path}`;

export function title(
    conversation: { name: string | null; direct_key: string | null },
    participants: Participant[],
    me: Ref,
) {
    if (conversation.name) return conversation.name;
    const others = participants.filter((p) => participantKey(p) !== key(me));
    return others.map((p) => p.details?.name ?? participantKey(p)).join(', ') || 'Just you';
}

export function timeOf(iso: string) {
    return new Date(iso).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
}
