import { useState } from "react";
import clsx from "clsx";
import { LayoutGrid, Redo2, Undo2, Wand2 } from "lucide-react";

// The editors' tools, the same in both: Undo and Redo, and how the canvas is
// laid out (arranged automatically, or by hand with Tidy up).

const mac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.userAgent);
const mod = mac ? "⌘" : "Ctrl+";

const tool = "flex min-h-8 shrink-0 items-center gap-1.5 rounded-md px-2 text-[12.5px] text-fg-2 hover:bg-surface-2 hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent max-sm:min-h-10 max-sm:min-w-10 max-sm:justify-center";

export function UndoRedo({ canUndo, canRedo, onUndo, onRedo }: { canUndo: boolean; canRedo: boolean; onUndo: () => void; onRedo: () => void }) {
  return (
    <div role="group" aria-label="Undo and redo" className="flex shrink-0 items-center">
      <button type="button" className={tool} disabled={!canUndo} onClick={onUndo} aria-label="Undo" title={`Undo (${mod}Z)`}>
        <Undo2 size={15} aria-hidden="true" />
      </button>
      <button type="button" className={tool} disabled={!canRedo} onClick={onRedo} aria-label="Redo" title={`Redo (${mod}${mac ? "⇧Z" : "Y"})`}>
        <Redo2 size={15} aria-hidden="true" />
      </button>
    </div>
  );
}

/** "Arrange automatically" (on: the layout places every node) and, off, Tidy up once. */
export function LayoutTools({ auto, onAuto, onTidy, hint }: { auto: boolean; onAuto: (on: boolean) => void; onTidy: () => void; hint: string }) {
  return (
    <div className="flex shrink-0 items-center gap-1">
      <button
        type="button"
        aria-pressed={auto}
        onClick={() => onAuto(!auto)}
        title={auto ? `${hint} Turn off to place the nodes by hand.` : "Turn on to have every node placed for you"}
        className={clsx(tool, "border", auto ? "border-accent/60 bg-accent-soft text-fg" : "border-line-strong")}
      >
        <LayoutGrid size={14} aria-hidden="true" /> <span className="max-sm:sr-only">Arrange automatically</span>
      </button>
      {!auto && (
        <button type="button" className={tool} onClick={onTidy} title="Lay the nodes out once, in the order they run; your moves after it stay">
          <Wand2 size={14} aria-hidden="true" /> <span className="max-sm:sr-only">Tidy up</span>
        </button>
      )}
    </div>
  );
}

/** Where an editor's choice is remembered: this browser's storage, or (in a plugin's frame, which has none) what its bridge keeps. */
export interface Remember {
  get(key: string): string | null;
  set(key: string, value: string): void;
}

const browser: Remember = {
  get: (key) => localStorage.getItem(key),
  set: (key, value) => localStorage.setItem(key, value),
};

/** Whether an editor arranges its canvas automatically, remembered in this browser (on at first). */
export function useArrange(key: string, remember: Remember = browser): [boolean, (on: boolean) => void] {
  const [auto, setAuto] = useState(() => {
    try {
      return remember.get(key) !== "off";
    } catch {
      return true;
    }
  });

  const set = (on: boolean) => {
    setAuto(on);

    try {
      remember.set(key, on ? "on" : "off");
    } catch {
      // Remembering it is a convenience.
    }
  };

  return [auto, set];
}
