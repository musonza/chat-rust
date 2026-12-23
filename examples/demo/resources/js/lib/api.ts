import { echo } from '@laravel/echo-react';

// ------------------------------------------------------------------ types

export interface Ref {
    kind: string;
    /** Participant ids are strings in the API, such as "42". */
    id: string;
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
    messageable_id: string;
    role: string;
    last_read_message_id: number | null;
    muted_at?: string | null;
    muted_until?: string | null;
    pinned_at?: string | null;
    details: Details | null;
}

export interface Conversation {
    id: number;
    name: string | null;
    direct_key: string | null;
    last_message_id: number | null;
    last_message_at: string | null;
    /** Part of the names of its channels. It goes up when members change. */
    channel_version: number;
    /** My own membership: role, mute and pin. */
    participant: Participant;
    /** The first 10 members; `withMembers` loads the rest. */
    participants: Participant[];
    participant_count: number;
    unread_count: number;
}

/** The channel a conversation's live events are on now, without `private-`. */
export function conversationChannel(conversation: Pick<Conversation, 'id' | 'channel_version'>) {
    return `chat.conversations.${conversation.id}.${conversation.channel_version}`;
}

export interface InboxEntry {
    conversation: Omit<Conversation, 'participant' | 'participants' | 'participant_count' | 'unread_count'>;
    /** My own membership: read position, mute and pin. */
    participant: Participant;
    unread_count: number;
    unread_mention_count: number;
    /** The first 10 members. */
    participants: Participant[];
    participant_count: number;
    /** Pass the last entry's as `before` for the next page. */
    cursor: string;
}

export interface Reaction {
    reaction: string;
    count: number;
    reacted: boolean;
}

export interface Attachment {
    id: number;
    message_id: number;
    name: string;
    mime_type: string | null;
    size: number;
    is_image: boolean;
    url?: string;
}

/**
 * What the public demo sends in place of files (see DEPLOY.md): their names
 * and sizes, never their contents. `auto_body` marks a body the chat screen
 * wrote ("Shared photo.png") because the sender typed none.
 */
export interface DemoUpload {
    auto_body: boolean;
    files: { name: string; size: number; is_image: boolean }[];
}

export function demoUpload(message: Pick<Message, 'data'>): DemoUpload | null {
    const upload = (message.data as { demo_upload?: DemoUpload } | null)?.demo_upload;
    return upload && Array.isArray(upload.files) ? upload : null;
}

export interface ReplyPreview {
    id: number;
    sender_type: string;
    sender_id: string;
    type: string;
    body: string;
    attachment_count: number;
    unsent_at: string | null;
}

/** Where a message in someone's notes was copied from. */
export interface SavedFrom {
    conversation_id: number;
    message_id: number;
    sender_type: string;
    sender_id: string;
    sent_at: string;
}

export interface Message {
    id: number;
    conversation_id: number;
    sender_type: string;
    sender_id: string;
    type: string;
    body: string;
    data: unknown;
    reply_to_id: number | null;
    saved_from: SavedFrom | null;
    edited_at: string | null;
    unsent_at: string | null;
    created_at: string;
    sender_details?: Details | null;
    reactions?: Reaction[];
    attachments?: Attachment[];
    reply_count?: number;
    reply_to?: ReplyPreview | null;
    pinned?: boolean;
    mentions?: Ref[];
    /** Details for who sent the original of a saved message. */
    saved_from_details?: Details | null;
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
    // FormData sets its own multipart Content-Type, with the boundary.
    const form = body instanceof FormData;
    if (body !== undefined && !form) headers['Content-Type'] = 'application/json';

    const response = await fetch(path, {
        method,
        credentials: 'same-origin',
        headers,
        body: body === undefined ? undefined : form ? body : JSON.stringify(body),
    });

    if (response.status === 429) {
        const wait = Number(response.headers.get('Retry-After')) || 60;
        throw new Error(`Slow down a little: the public demo limits how fast you can send. Try again in ${wait}s.`);
    }
    if (!response.ok) {
        const error = await response.json().catch(() => ({}));
        throw new Error(error.message ?? `${method} ${path} failed (${response.status})`);
    }

    return response.status === 204 ? (undefined as T) : ((await response.json()) as T);
}

export const chat = (path: string) => `/api/chat${path}`;

/** One member of a conversation, in the routes that remove them or set their role. */
export const memberPath = (base: string, who: Ref, rest = '') =>
    `${base}/participants/${encodeURIComponent(who.id)}${rest}?kind=${encodeURIComponent(who.kind)}`;

/**
 * Where an attachment is served to members. Broadcast messages carry files
 * without signed links, so the demo always uses this route, which works for
 * both and never expires.
 */
export const attachmentUrl = (message: Pick<Message, 'conversation_id' | 'id'>, attachment: Attachment) =>
    chat(`/conversations/${message.conversation_id}/messages/${message.id}/attachments/${attachment.id}`);

export function fileSize(bytes: number) {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

export function isMuted(participant: Participant | undefined) {
    if (!participant?.muted_at) return false;
    return !participant.muted_until || new Date(participant.muted_until) > new Date();
}

/** The conversation with up to 500 members, for the mention picker and read receipts. */
export async function withMembers(conversation: Conversation): Promise<Conversation> {
    if (conversation.participants.length >= conversation.participant_count) return conversation;
    const participants = await api<Participant[]>(
        'GET',
        chat(`/conversations/${conversation.id}/participants?limit=500`),
    );
    return { ...conversation, participants };
}

/** A one-line description of a message, for previews and search results. */
export function summary(message: { body: string; unsent_at: string | null; attachments?: Attachment[] }) {
    if (message.unsent_at) return 'Unsent message';
    if (message.body) return message.body;
    const files = message.attachments?.length ?? 0;
    return files === 1 ? `📎 ${message.attachments![0].name}` : `📎 ${files} files`;
}

/** Whether this is someone's direct conversation with themselves. */
export function isNotesToSelf(conversation: { direct_key: string | null }, participants: Participant[]) {
    return conversation.direct_key !== null && participants.length === 1;
}

export function title(
    conversation: { name: string | null; direct_key: string | null },
    participants: Participant[],
    me: Ref,
) {
    if (conversation.name) return conversation.name;
    if (isNotesToSelf(conversation, participants)) return 'Notes to self';
    const others = participants.filter((p) => participantKey(p) !== key(me));
    return others.map((p) => p.details?.name ?? participantKey(p)).join(', ') || 'Just you';
}

export function timeOf(iso: string) {
    return new Date(iso).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
}
