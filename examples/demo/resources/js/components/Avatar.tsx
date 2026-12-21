import type { Details } from '../lib/api';

export default function Avatar({
    details,
    size = 9,
    online,
}: {
    details?: Details | null;
    size?: number;
    online?: boolean;
}) {
    const px = size * 4;
    return (
        <span className="relative inline-flex shrink-0" style={{ width: px, height: px }}>
            <span
                className="inline-flex h-full w-full items-center justify-center rounded-full text-xs font-semibold text-white"
                style={{ background: details?.color ?? '#94a3b8' }}
            >
                {details?.bot ? '✦' : (details?.initials ?? '?')}
            </span>
            {online !== undefined && (
                <span
                    className={`absolute right-0 bottom-0 h-2.5 w-2.5 rounded-full ring-2 ring-white ${online ? 'bg-emerald-500' : 'bg-slate-300'}`}
                />
            )}
        </span>
    );
}
