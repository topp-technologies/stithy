import { useSyncExternalStore } from "react";

// Whether the board assistant is open beside the page (wide screens): it
// stays open from page to page until it's closed, for this tab.

const KEY = "stithy.assistant.panel";
const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return sessionStorage.getItem(KEY) === "open";
  } catch {
    return false;
  }
}

let open = read();

export function setAssistantPanel(next: boolean) {
  open = next;

  try {
    if (next) sessionStorage.setItem(KEY, "open");
    else sessionStorage.removeItem(KEY);
  } catch {
    // No storage: open for this page's life only.
  }

  listeners.forEach((l) => l());
}

export function useAssistantPanel(): boolean {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);

      return () => listeners.delete(cb);
    },
    () => open,
  );
}
