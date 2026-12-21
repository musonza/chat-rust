import { type Details, type Message, senderKey } from '../lib/api';
import { MessageHit } from './MessageItem';
import { SidePanel } from './ThreadPanel';

interface Props {
    pins: Message[];
    detailsByKey: Record<string, Details | null>;
    onJump: (messageId: number) => void;
    onUnpin: (message: Message) => void;
    onClose: () => void;
}

/** The conversation's pinned messages, newest pin first. */
export default function PinsPanel({ pins, detailsByKey, onJump, onUnpin, onClose }: Props) {
    return (
        <SidePanel title={`Pinned messages (${pins.length})`} onClose={onClose}>
            {pins.length === 0 ? (
                <p className="p-4 text-sm text-slate-500">
                    Nothing pinned yet. Hover a message and choose Pin: it's pinned for everyone here.
                </p>
            ) : (
                <ul className="flex-1 divide-y divide-slate-100 overflow-y-auto">
                    {pins.map((message) => (
                        <li key={message.id} className="group relative">
                            <MessageHit
                                message={message}
                                details={message.sender_details ?? detailsByKey[senderKey(message)]}
                                names={[]}
                                onClick={() => onJump(message.id)}
                            />
                            <button
                                type="button"
                                onClick={() => onUnpin(message)}
                                className="invisible absolute top-2 right-3 rounded bg-white px-1.5 text-xs text-slate-500 shadow-sm group-hover:visible hover:text-slate-800"
                            >
                                Unpin
                            </button>
                        </li>
                    ))}
                </ul>
            )}
        </SidePanel>
    );
}
