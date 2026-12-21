import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';
import { configureEcho } from '@laravel/echo-react';

import { xsrfToken } from './lib/api';

// Reverb, with the browser's session doing the authorizing. Chat events
// broadcast under their struct names, so turn off Echo's namespace.
configureEcho({
    broadcaster: 'reverb',
    key: import.meta.env.VITE_REVERB_APP_KEY,
    wsHost: import.meta.env.VITE_REVERB_HOST,
    wsPort: Number(import.meta.env.VITE_REVERB_PORT ?? 8080),
    wssPort: Number(import.meta.env.VITE_REVERB_PORT ?? 443),
    forceTLS: (import.meta.env.VITE_REVERB_SCHEME ?? 'http') === 'https',
    enabledTransports: ['ws', 'wss'],
    namespace: false,
    authorizer: (channel: { name: string }) => ({
        authorize: (
            socketId: string,
            callback: (error: Error | null, data: { auth: string; channel_data?: string } | null) => void,
        ) => {
            fetch('/broadcasting/auth', {
                method: 'POST',
                credentials: 'same-origin',
                headers: {
                    Accept: 'application/json',
                    'Content-Type': 'application/json',
                    'X-XSRF-TOKEN': xsrfToken(),
                },
                body: JSON.stringify({ socket_id: socketId, channel_name: channel.name }),
            })
                .then(async (response) => {
                    if (!response.ok) throw new Error(`Subscription refused (${response.status})`);
                    callback(null, await response.json());
                })
                .catch((error: Error) => callback(error, null));
        },
    }),
});

void createInertiaApp({
    serverHead: true,
    progress: {
        color: '#6366f1',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
