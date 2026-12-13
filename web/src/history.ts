import { useCallback, useEffect, useRef, useState } from "react";

// Undo and redo for an editor's draft: every change is a step back, typing in
// one field counts as one (until the field is left), and the keys work outside text fields (inside
// them, the browser's own undo of the text applies).

/** How many changes can be undone. */
const LIMIT = 100;

export interface Stacks<T> {
  past: T[];
  present: T;
  future: T[];
}

export interface History<T> {
  value: T;
  /** Everything, to hand on to the same editor opened again (a new one, once created). */
  stacks: Stacks<T>;
  /** A change: one step back for undo, unless it continues typing in the same field. */
  set: (next: T) => void;
  /** A change made from the current value. */
  update: (change: (current: T) => T) => void;
  /** The same state shown differently (e.g. laid out): no step of its own. */
  replace: (value: T) => void;
  /** A new start, with nothing to undo (another version loaded, a fresh editor). */
  reset: (value: T) => void;
  undo: () => void;
  redo: () => void;
  canUndo: boolean;
  canRedo: boolean;
}

/** A text field taking typing, whose changes continue one another. */
const typingIn = (el: Element | null) =>
  el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && !["checkbox", "radio", "button", "submit", "range", "color", "file"].includes(el.type)) || (el instanceof HTMLElement && el.isContentEditable);

/** The history of a draft, starting from what `initial` gives, or going on from `from`. */
export function useHistory<T>(initial: () => T, from?: Stacks<T>): History<T> {
  const [stacks, setStacks] = useState<Stacks<T>>(() => from ?? { past: [], present: initial(), future: [] });
  // The field typed in last: more typing there is the same change, until the focus leaves it.
  const last = useRef<Element | null>(null);

  useEffect(() => {
    const left = (e: FocusEvent) => {
      if (e.target === last.current) last.current = null;
    };

    document.addEventListener("focusout", left);

    return () => document.removeEventListener("focusout", left);
  }, []);

  const update = useCallback((change: (current: T) => T) => {
    const el = document.activeElement;
    const continues = typingIn(el) && last.current === el;
    last.current = typingIn(el) ? el : null;

    setStacks((s) => {
      const value = change(s.present);

      // What changes nothing (a Tidy up of tidy nodes) is no step.
      if (Object.is(value, s.present) || JSON.stringify(value) === JSON.stringify(s.present)) return s;

      if (continues && s.past.length) {
        // Typed back to where the typing started (the field's own undo): no step is left.
        const start = s.past[s.past.length - 1];

        if (JSON.stringify(start) === JSON.stringify(value)) {
          // Typing on starts a step of its own, not one with the change before.
          last.current = null;

          return { past: s.past.slice(0, -1), present: value, future: [] };
        }

        return { past: s.past, present: value, future: [] };
      }

      return { past: [...s.past, s.present].slice(-LIMIT), present: value, future: [] };
    });
  }, []);

  const set = useCallback((next: T) => update(() => next), [update]);

  const replace = useCallback((value: T) => setStacks((s) => ({ ...s, present: value })), []);

  const reset = useCallback((value: T) => {
    last.current = null;
    setStacks({ past: [], present: value, future: [] });
  }, []);

  const undo = useCallback(() => {
    last.current = null;
    setStacks((s) => (s.past.length ? { past: s.past.slice(0, -1), present: s.past[s.past.length - 1]!, future: [s.present, ...s.future] } : s));
  }, []);

  const redo = useCallback(() => {
    last.current = null;
    setStacks((s) => (s.future.length ? { past: [...s.past, s.present], present: s.future[0]!, future: s.future.slice(1) } : s));
  }, []);

  return { value: stacks.present, stacks, set, update, replace, reset, undo, redo, canUndo: stacks.past.length > 0, canRedo: stacks.future.length > 0 };
}

/**
 * The node a change from `from` to `to` is about, to select after an undo or
 * redo: one that came back, changed or moved, else where a connection changed.
 */
export function changedNode(from: { nodes: { id: string }[]; edges: { from: string; to: string }[] }, to: { nodes: { id: string }[]; edges: { from: string; to: string }[] }): string | undefined {
  const before = new Map(from.nodes.map((n) => [n.id, JSON.stringify(n)]));
  const node = to.nodes.find((n) => before.get(n.id) !== JSON.stringify(n));

  if (node) return node.id;
  const key = (e: { from: string; to: string }) => JSON.stringify(e);
  const had = new Set(from.edges.map(key));
  const has = new Set(to.edges.map(key));
  const edge = to.edges.find((e) => !had.has(key(e))) ?? from.edges.find((e) => !has.has(key(e)));

  return edge && to.nodes.some((n) => n.id === edge.from) ? edge.from : undefined;
}

/** Ctrl/Cmd+Z undoes, Ctrl/Cmd+Shift+Z and Ctrl+Y redo, while the focus isn't in a text field or a dialog. */
export function useUndoKeys(history: Pick<History<unknown>, "undo" | "redo">, enabled = true) {
  const { undo, redo } = history;

  useEffect(() => {
    if (!enabled) return;

    const key = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const target = e.target instanceof Element ? e.target : null;

      if (typingIn(target) || target?.closest("select, [role=dialog]")) return;
      const k = e.key.toLowerCase();

      if (k === "z" && !e.shiftKey) undo();
      else if ((k === "z" && e.shiftKey) || (k === "y" && e.ctrlKey)) redo();
      else return;

      e.preventDefault();
    };

    window.addEventListener("keydown", key);

    return () => window.removeEventListener("keydown", key);
  }, [undo, redo, enabled]);
}
