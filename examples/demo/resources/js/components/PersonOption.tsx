import { key, type Ref } from '../lib/api';

interface Props {
    person: Ref & { name: string };
    picked: Ref[];
    onChange: (picked: Ref[]) => void;
}

/** A checkbox for someone who can join a conversation: a person, or Ada. */
export default function PersonOption({ person, picked, onChange }: Props) {
    const others = picked.filter((other) => key(other) !== key(person));
    const checked = others.length < picked.length;

    return (
        <li>
            <label className="flex cursor-pointer items-center gap-3 rounded-lg px-2 py-1.5 pointer-coarse:py-2.5 hover:bg-slate-50">
                <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => onChange(checked ? others : [...picked, person])}
                />
                {person.name}
                {person.kind === 'bot' && (
                    <span className="text-xs text-slate-500">
                        <span className="mr-1 rounded bg-indigo-100 px-1 text-indigo-700">bot</span>
                        answers @{person.name.toLowerCase()} in groups
                    </span>
                )}
            </label>
        </li>
    );
}
