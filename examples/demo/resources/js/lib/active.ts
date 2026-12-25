/** How long after the last touch, key press or scroll someone still counts as using the page. */
const IDLE_MS = 5 * 60_000;

const INPUTS = ['pointerdown', 'pointermove', 'keydown', 'scroll', 'touchstart'];

/**
 * Calls `run` now and every `ms`, but only while the tab is visible and
 * someone is using it. It runs again as soon as they come back. A tab left
 * open would otherwise call the server all day, and a hosted server and
 * database that sleep when idle would never get to. Returns a function that
 * stops it.
 */
export function whileActive(run: () => void, ms: number) {
    let usedAt = Date.now();
    let ranAt = 0;

    const tick = () => {
        const now = Date.now();
        if (document.visibilityState !== 'visible' || now - usedAt >= IDLE_MS) return;
        ranAt = now;
        run();
    };
    const used = () => {
        const wasIdle = Date.now() - usedAt >= IDLE_MS;
        usedAt = Date.now();
        // Not when it ran moments ago, as when the tab was just opened.
        if (wasIdle && usedAt - ranAt >= ms) tick();
    };
    // Coming back to the tab counts as using it.
    const shown = () => {
        if (document.visibilityState !== 'visible') return;
        usedAt = Date.now();
        tick();
    };

    tick();
    const timer = setInterval(tick, ms);
    INPUTS.forEach((input) => window.addEventListener(input, used, { capture: true, passive: true }));
    document.addEventListener('visibilitychange', shown);
    return () => {
        clearInterval(timer);
        INPUTS.forEach((input) => window.removeEventListener(input, used, { capture: true }));
        document.removeEventListener('visibilitychange', shown);
    };
}
