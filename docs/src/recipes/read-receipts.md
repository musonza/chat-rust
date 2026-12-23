# "Seen by" read receipts

**Goal:** under your latest message, show who has read it ("Seen by Alice, Carol"), updated live as they read.

**Uses:** each participant's `last_read_message_id`, `POST /conversations/{id}/read`, and the `MessagesRead` event.

## How read state works

Each member has one read position, `last_read_message_id`: everything up to that id is read. So "has Carol seen message 120?" is `carol.last_read_message_id >= 120`, with no per-message rows. The position moves when a member marks the conversation read, and when they send a message (sending counts as reading everything before it).

`GET /conversations/{id}` returns the first 10 members with their positions (`GET /conversations/{id}/participants` lists everyone, a page at a time):

```json
{
  "id": 7,
  "name": "Launch team",
  "unread_count": 0,
  "participant_count": 2,
  "participants": [
    { "messageable_type": "user", "messageable_id": "2", "last_read_message_id": 120, "details": { "name": "Bob" } },
    { "messageable_type": "user", "messageable_id": "3", "last_read_message_id": 118, "details": { "name": "Carol" } }
  ]
}
```

## Marking read

Mark the conversation read when its messages are actually on screen: when it opens, and when a message arrives while the window has focus.

```ts
await api('POST', `/conversations/${id}/read`);

window.addEventListener('focus', () => void api('POST', `/conversations/${id}/read`));
```

In Rust it's `conversation.mark_read(&user).await?`. Either way, if the position moved, everyone in the conversation gets `MessagesRead { by, last_read_message_id }`.

## Showing it

Keep the participants from `GET /conversations/{id}` in state, and move positions forward on `MessagesRead`, and on `MessageSent` for its sender:

```tsx
import { useEcho } from '@laravel/echo-react';
import { useState } from 'react';

type Ref = { kind: string; id: string };
interface Participant {
    messageable_type: string;
    messageable_id: string;
    last_read_message_id: number | null;
    details: { name: string; bot?: boolean } | null;
}

const key = (p: Participant) => `${p.messageable_type}:${p.messageable_id}`;
const refKey = (r: Ref) => `${r.kind}:${r.id}`;

function useReadPositions(conversationId: number, initial: Participant[]) {
    const [participants, setParticipants] = useState(initial);

    const moveTo = (who: string, messageId: number) =>
        setParticipants((all) =>
            all.map((p) =>
                key(p) === who && (p.last_read_message_id ?? 0) < messageId
                    ? { ...p, last_read_message_id: messageId }
                    : p,
            ),
        );

    useEcho(`chat.conversations.${conversationId}.${channelVersion}`, 'MessagesRead', (e: { by: Ref; last_read_message_id: number }) =>
        moveTo(refKey(e.by), e.last_read_message_id),
    );
    useEcho(`chat.conversations.${conversationId}.${channelVersion}`, 'MessageSent', (e: { sender: Ref; message_id: number }) =>
        moveTo(refKey(e.sender), e.message_id),
    );

    return participants;
}

function seenBy(participants: Participant[], me: string, lastMine: { id: number } | undefined): string[] {
    if (!lastMine) return [];
    return participants
        .filter((p) => key(p) !== me && !p.details?.bot)
        .filter((p) => (p.last_read_message_id ?? 0) >= lastMine.id)
        .map((p) => p.details?.name ?? 'Someone');
}
```

Then under your latest message that wasn't unsent:

```tsx
{seen.length > 0 && <span>Seen by {seen.join(', ')}</span>}
```

## Notes

- Only show receipts under your *latest* message: earlier ones are implied.
- In a direct conversation, "Seen" alone reads better than "Seen by Alice".
- Bots never mark anything read, so leave them out, as above. The `bot` flag comes from your [participant details](../guides/participant-details.md) hook.
- If some people shouldn't share receipts, don't show them to others: the position is still needed for their own unread counts.
