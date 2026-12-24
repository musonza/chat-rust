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
                    Nothing pinned yet. Choose Pin on a message: it's pinned for everyone here.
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
                                className="mb-2 ml-13 rounded px-2 py-1.5 text-xs text-slate-500 hover:text-slate-800 md:pointer-fine:invisible md:pointer-fine:absolute md:pointer-fine:top-2 md:pointer-fine:right-3 md:pointer-fine:m-0 md:pointer-fine:bg-white md:pointer-fine:px-1.5 md:pointer-fine:py-0 md:pointer-fine:shadow-sm md:pointer-fine:group-hover:visible"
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
