import { useSyncExternalStore } from "react";

/**
 * The app whose page stays behind an open side panel (wide screens): the
 * top bar marks that one, not the panel's (an agent opened from the board
 * or a task stays under Board).
 */
let current: string | null = null;
const listeners = new Set<() => void>();

export function setPanelApp(app: string | null) {
  if (app === current) return;
  current = app;

  for (const listener of listeners) listener();
}

export function usePanelApp() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);

      return () => void listeners.delete(listener);
    },
    () => current,
  );
}
