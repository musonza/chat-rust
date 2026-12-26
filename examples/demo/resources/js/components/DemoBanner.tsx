/** Says on every signed-in screen that this isn't a real chat service. */
export default function DemoBanner() {
    return (
        <div
            role="note"
            className="shrink-0 bg-slate-900 px-4 py-1.5 text-center text-xs font-medium text-balance text-white"
        >
            Demo app with sample people and chats. Not a real chat service.
        </div>
    );
}
