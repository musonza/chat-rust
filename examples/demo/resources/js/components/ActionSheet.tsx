import { type ReactNode, useEffect, useRef } from 'react';

export interface SheetAction {
    label: string;
    onClick: () => void;
    danger?: boolean;
}

interface Props {
    title: string;
    actions: SheetAction[];
    onClose: () => void;
    /** Shown above the actions. */
    children?: ReactNode;
}

/** Actions in a sheet at the bottom of the screen, for touch and small screens. */
export default function ActionSheet({ title, actions, onClose, children }: Props) {
    const dialog = useRef<HTMLDialogElement>(null);

    useEffect(() => {
        dialog.current?.showModal();
    }, []);

    return (
        <dialog
            ref={dialog}
            aria-label={title}
            onClose={onClose}
            onClick={(e) => {
                // The backdrop counts as the dialog itself.
                if (e.target === e.currentTarget) onClose();
            }}
            className="mx-auto mt-auto mb-0 max-h-[85dvh] w-full max-w-md overflow-y-auto rounded-t-2xl bg-white text-slate-900 shadow-xl backdrop:bg-slate-900/30"
        >
            <div className="p-2 pb-4">
                {children}
                {actions.map((action) => (
                    <button
                        type="button"
                        key={action.label}
                        onClick={() => {
                            onClose();
                            action.onClick();
                        }}
                        className={`block w-full rounded-lg px-4 py-3 text-left active:bg-slate-100 ${
                            action.danger ? 'text-rose-600' : ''
                        }`}
                    >
                        {action.label}
                    </button>
                ))}
                <button
                    type="button"
                    onClick={onClose}
                    className="mt-1 block w-full rounded-lg border-t border-slate-100 px-4 py-3 text-left text-slate-500 active:bg-slate-100"
                >
                    Cancel
                </button>
            </div>
        </dialog>
    );
}
