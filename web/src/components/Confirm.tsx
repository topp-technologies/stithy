import { useState, useSyncExternalStore } from "react";

import { Dialog } from "./Dialog";
import { Button } from "./ui";

/** A question asked in the page, instead of the browser's own confirm(). */
type Question = {
  title: string;
  text?: string;
  /** The button that says yes, e.g. "Remove". */
  confirm: string;
  /** Yes deletes or removes something. */
  danger?: boolean;
  /** A box to tick along with yes, e.g. "Delete the branch too"; its answer comes with yes. */
  option?: string;
  answer: (yes: boolean, ticked?: boolean) => void;
};

let current: Question | null = null;
const listeners = new Set<() => void>();

function set(q: Question | null) {
  current = q;
  listeners.forEach((l) => l());
}

/**
 * Asks in the page and resolves to the answer: `if (await ask({...})) …`.
 * The page needs a `<ConfirmHost />` (the app shell has one).
 */
export function ask(q: Omit<Question, "answer">): Promise<boolean> {
  current?.answer(false);

  return new Promise((resolve) => {
    set({
      ...q,
      answer: (yes) => {
        set(null);
        resolve(yes);
      },
    });
  });
}

/** Like `ask`, with a box to tick: resolves to null for no, else to whether it was ticked. */
export function askWithOption(q: Omit<Question, "answer"> & { option: string }): Promise<{ ticked: boolean } | null> {
  current?.answer(false);

  return new Promise((resolve) => {
    set({
      ...q,
      answer: (yes, ticked) => {
        set(null);
        resolve(yes ? { ticked: !!ticked } : null);
      },
    });
  });
}

export function ConfirmHost() {
  const q = useSyncExternalStore(
    (l) => {
      listeners.add(l);

      return () => listeners.delete(l);
    },
    () => current,
  );

  const [ticked, setTicked] = useState(false);

  const answer = (yes: boolean) => {
    q?.answer(yes, ticked);
    setTicked(false);
  };

  return (
    <Dialog open={q !== null} onClose={() => answer(false)} title={q?.title ?? ""}>
      {q && (
        <div className="flex flex-col gap-4 text-[13.5px]">
          {q.text && <p className="text-fg-2">{q.text}</p>}
          {q.option && (
            <label className="flex items-center gap-2 text-fg-2">
              <input type="checkbox" checked={ticked} onChange={(e) => setTicked(e.target.checked)} className="size-4 accent-accent" />
              {q.option}
            </label>
          )}
          <div className="flex justify-end gap-2">
            <Button onClick={() => answer(false)}>Cancel</Button>
            <Button variant={q.danger ? "danger" : "primary"} onClick={() => answer(true)}>
              {q.confirm}
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
