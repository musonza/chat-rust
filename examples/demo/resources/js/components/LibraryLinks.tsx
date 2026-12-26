const links = [
    { name: 'GitHub', url: 'https://github.com/musonza/chat-rust' },
    { name: 'Docs', url: 'https://musonza.github.io/chat-rust/' },
    { name: 'crates.io', url: 'https://crates.io/crates/musonza-chat' },
];

/** Where to find the musonza-chat crate. Opens in a new tab, so the demo stays open. */
export default function LibraryLinks() {
    return (
        <nav aria-label="musonza-chat" className="flex gap-3">
            {links.map(({ name, url }) => (
                <a
                    key={name}
                    href={url}
                    target="_blank"
                    rel="noopener"
                    className="py-2 font-medium text-indigo-600 hover:underline"
                >
                    {name}
                </a>
            ))}
        </nav>
    );
}
