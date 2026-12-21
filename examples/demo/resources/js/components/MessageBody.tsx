import { type Attachment, attachmentUrl, fileSize, type Message } from '../lib/api';

/**
 * A message's text with its @mentions highlighted, then its files: images
 * as previews, anything else as a download.
 */
export default function MessageBody({
    message,
    names,
    mine,
}: {
    message: Message;
    /** Names (first names, and handles such as "ada") that count as mentions. */
    names: string[];
    mine: boolean;
}) {
    const files = message.attachments ?? [];
    const images = files.filter((file) => file.is_image);
    const others = files.filter((file) => !file.is_image);

    return (
        <>
            {message.body && <Highlighted text={message.body} names={names} mine={mine} />}
            {images.length > 0 && (
                <div className={`grid gap-1 ${message.body ? 'mt-2' : ''} ${images.length > 1 ? 'grid-cols-2' : ''}`}>
                    {images.map((image) => (
                        <a key={image.id} href={attachmentUrl(message, image)} target="_blank" rel="noreferrer">
                            <img
                                src={attachmentUrl(message, image)}
                                alt={image.name}
                                className="max-h-60 w-full rounded-lg object-cover"
                            />
                        </a>
                    ))}
                </div>
            )}
            {others.map((file) => (
                <FileChip key={file.id} message={message} file={file} mine={mine} />
            ))}
        </>
    );
}

function FileChip({ message, file, mine }: { message: Message; file: Attachment; mine: boolean }) {
    return (
        <a
            href={attachmentUrl(message, file)}
            className={`mt-2 flex items-center gap-2 rounded-lg px-2 py-1.5 ${
                mine ? 'bg-indigo-500 hover:bg-indigo-400' : 'bg-slate-100 hover:bg-slate-200'
            }`}
        >
            <span className="text-lg">📄</span>
            <span className="min-w-0">
                <span className="block truncate font-medium">{file.name}</span>
                <span className={`block text-xs ${mine ? 'text-indigo-100' : 'text-slate-500'}`}>
                    {fileSize(file.size)}
                </span>
            </span>
        </a>
    );
}

function escape(text: string) {
    return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function Highlighted({ text, names, mine }: { text: string; names: string[]; mine: boolean }) {
    if (names.length === 0) return <>{text}</>;
    const pattern = new RegExp(`(@(?:${names.map(escape).join('|')}))(?![\\w])`, 'gi');
    return (
        <>
            {text.split(pattern).map((part, index) =>
                index % 2 === 1 ? (
                    <span
                        key={index}
                        className={`rounded px-0.5 font-semibold ${mine ? 'bg-indigo-500' : 'bg-amber-100 text-amber-900'}`}
                    >
                        {part}
                    </span>
                ) : (
                    part
                ),
            )}
        </>
    );
}
