/** Below Tailwind's `md`: the inbox and the conversation take turns filling the screen. */
export const isPhone = () => window.matchMedia('(width < 48rem)').matches;

/** Below Tailwind's `lg`: a side panel covers the conversation instead of sitting beside it. */
export const panelCovers = () => window.matchMedia('(width < 64rem)').matches;

/** The main way to point is a finger: focusing a field opens the keyboard. */
export const isTouch = () => window.matchMedia('(pointer: coarse)').matches;
