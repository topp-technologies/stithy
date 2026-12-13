// Where in the Automations page the person is, kept in its address (`?at=`):
// none is the list, "new" a new automation (with "?proposal" what the
// assistant proposed), otherwise an automation's id.

import { useSyncExternalStore } from "react";

import { frame } from "../frame";

let at: string | null = null;

// Elsewhere than on the page (beside the assistant): the page, to go to.
let page: string | null = null;

const listeners = new Set<() => void>();

/** Where the page starts: the address's, once connected. `elsewhere`: the page's path, when the view isn't on it. */
export function startAt(start: string | null, elsewhere: string | null = null) {
  at = start;
  page = elsewhere;
}

export function useAt(): string | null {
  return useSyncExternalStore(
    (fn) => {
      listeners.add(fn);

      return () => listeners.delete(fn);
    },
    () => at,
  );
}

/** Goes to another part of the page (from elsewhere: to the page, there). */
export function goAt(next: string | null) {
  if (page !== null) {
    void frame().go(next === null ? page : `${page}?at=${encodeURIComponent(next)}`);

    return;
  }

  at = next;

  for (const fn of listeners) fn();
  void frame().setAt(next);
}

/** Opens a page of Stithy: a session, the assistant. */
export const goTo = (path: string) => void frame().go(path);
