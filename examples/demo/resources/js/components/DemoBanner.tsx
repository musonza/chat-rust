/** Says on every signed-in screen that the app is a demo, and that its chat works. */
export default function DemoBanner() {
    return (
        <div
            role="note"
            className="shrink-0 bg-slate-900 px-4 py-1.5 text-center text-xs font-medium text-balance text-white"
        >
            This app is for demo purposes. The chat really works, so try it out.
        </div>
    );
}
