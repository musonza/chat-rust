# Loading older messages on scroll

**Goal:** open a conversation at its newest messages and load older ones as the reader scrolls up, without the page jumping and without repeating or skipping messages when new ones arrive meanwhile.

**Uses:** `MessagePage` cursor paging, `GET /conversations/{id}/messages?before=&limit=`.

## Why a cursor

Messages are paged by id, not by offset: "the 50 messages before #1234". When someone sends a message while you scroll back, an offset page would shift by one and show a message twice; a cursor page doesn't move. Every page comes newest first and leaves out what the reader can't see (messages from before they joined or cleared the conversation, and ones they deleted for themselves).

## In Rust

```rust
use musonza_chat::MessagePage;

let newest = conversation.messages_for(&me, MessagePage::latest(50)).await?;

// Older, from the oldest one you have
if let Some(oldest) = newest.last() {
    let older = conversation.messages_for(&me, MessagePage::before(oldest.id, 50)).await?;
    let more_to_load = older.len() == 50;
}
```

## In the browser

Keep messages oldest first for display, and fetch with `before` set to the oldest id you hold. A sentinel element at the top triggers the next page; restoring the distance from the bottom keeps the reader's place.

```tsx
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { api } from './api';

const PAGE = 50;

interface Message { id: number; body: string }

export function MessageList({ conversationId }: { conversationId: number }) {
    const [messages, setMessages] = useState<Message[]>([]); // oldest first
    const [done, setDone] = useState(false);
    const loading = useRef(false);
    const scroller = useRef<HTMLDivElement>(null);
    const sentinel = useRef<HTMLDivElement>(null);
    const keepFromBottom = useRef<number | null>(null);

    const loadOlder = useCallback(async () => {
        if (loading.current || done) return;
        loading.current = true;
        const oldest = messages[0];
        const query = oldest ? `&before=${oldest.id}` : '';
        const page = await api<Message[]>('GET', `/conversations/${conversationId}/messages?limit=${PAGE}${query}`);

        const el = scroller.current;
        if (el && oldest) keepFromBottom.current = el.scrollHeight - el.scrollTop;
        setMessages((current) => [...page.reverse(), ...current]);
        setDone(page.length < PAGE);
        loading.current = false;
    }, [conversationId, messages, done]);

    // Keep the reader's place when older messages land above.
    useLayoutEffect(() => {
        const el = scroller.current;
        if (!el) return;
        if (keepFromBottom.current !== null) {
            el.scrollTop = el.scrollHeight - keepFromBottom.current;
            keepFromBottom.current = null;
        } else if (messages.length <= PAGE) {
            el.scrollTop = el.scrollHeight; // first page: start at the bottom
        }
    }, [messages]);

    useEffect(() => {
        const observer = new IntersectionObserver(([entry]) => entry.isIntersecting && void loadOlder(), {
            root: scroller.current,
        });
        if (sentinel.current) observer.observe(sentinel.current);
        return () => observer.disconnect();
    }, [loadOlder]);

    return (
        <div ref={scroller} style={{ overflowY: 'auto', height: '100%' }}>
            {!done && <div ref={sentinel}>Loading…</div>}
            {messages.map((m) => (
                <p key={m.id}>{m.body}</p>
            ))}
        </div>
    );
}
```

Add new messages from `MessageSent` by id, not at the end of the array: two sent at almost the same moment can arrive in either order, and a page you just fetched may already hold one.

```ts
const add = (message: Message) =>
    setMessages((current) =>
        [...current.filter((m) => m.id !== message.id), message].sort((a, b) => a.id - b.id),
    );
```

When the event says `truncated`, the message was too long to broadcast whole; load it with `GET /conversations/{id}/messages?before={message id + 1}&limit=1` and pass that to `add`.

## Jumping to a message

To open a search result or a reply's original far back in history, load the page that ends just after it with `before = id + 1`, then page older and newer from there. The demo does this in [`ConversationPane.tsx`](https://github.com/musonza/chat-rust/blob/main/examples/demo/resources/js/components/ConversationPane.tsx).
