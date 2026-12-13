// A view of a plugin built from Stithy's own web code (knowledge's): it runs
// in the plugin's sandboxed frame and reaches Stithy only through the bridge
// of /plugin-sdk/stithy.js, as any plugin's view does.

import { useEffect, useRef } from "react";

import { ApiError, setTransport } from "../api";
import { num, text, type Raw } from "../parse";
import type { BoardFilters } from "../views";

/** What the bridge gives a view (see crates/stithyd/src/http/routes/plugin_sdk/stithy.d.ts). */
export interface Bridge {
  project: string | null;
  task: string | null;
  place: string;
  at: string | null;
  api(method: string, path: string, body?: Raw): Promise<Raw>;
  plugin(name: string, args?: Raw): Promise<Raw>;
  view: string;
  origin: string;
  person: string | null;
  /** On the board: its filters as they are now. */
  filters: BoardFilters | null;
  open(task: string): Promise<Raw>;
  go(path: string): Promise<Raw>;
  setAt(at: string | null): Promise<Raw>;
  startAgent(prompt: string): Promise<Raw>;
  dialog(open: { plugin: string; view: string; at?: string | null; title?: string | null }): Promise<Raw>;
  close(): Promise<Raw>;
  bar(buttons: BarButton[], onPress: (id: string) => void): Promise<Raw>;
  links: readonly { pattern: string; page: string }[];
  kept(key: string): string | null;
  keep(key: string, value: string | null): Promise<Raw>;
  delegate(scopes: string[]): Promise<Raw>;
  on(type: string, fn: (event: { type: string; filters?: BoardFilters }) => void): () => void;
}

/** A button in the bar above a page (see stithy.d.ts). */
export interface BarButton {
  id: string;
  label: string;
  icon?: string;
  primary?: boolean;
  disabled?: boolean;
  title?: string;
}

/** Puts a page's buttons into Stithy's bar above it while it shows; `onPress` hears which one, by its id. */
export function useBar(buttons: BarButton[], onPress: (id: string) => void) {
  const pressNow = useRef(onPress);
  pressNow.current = onPress;
  const shown = JSON.stringify(buttons);

  useEffect(() => {
    // SAFETY: the buttons this page just turned into this text.
    const parsed = JSON.parse(shown) as BarButton[];

    void frame().bar(parsed, (id) => pressNow.current(id)).catch(() => {});

    return () => void frame().bar([], () => {}).catch(() => {});
  }, [shown]);
}

declare global {
  interface Window {
    Stithy?: { connect(): Promise<Bridge> };
  }
}

let bridge: Bridge | null = null;

/** The bridge, when this page is a plugin's view and connected; else null. */
export function frameIfAny(): Bridge | null {
  return bridge;
}

/** The bridge, once connected. */
export function frame(): Bridge {
  if (!bridge) throw new Error("not connected to Stithy");

  return bridge;
}

/** Connects, and sends the API's requests through the bridge: the plugin's own paths to the plugin, the rest to Stithy as the person looking. */
export async function connect(own: (path: string) => boolean): Promise<Bridge> {
  if (!window.Stithy) throw new Error("Stithy's SDK isn't loaded");

  const b = await window.Stithy.connect();

  bridge = b;
  setTransport(async (path, init) => {
    try {
      if (own(path)) return await b.plugin("api", { method: init.method, path, body: init.body ?? null });

      return await b.api(init.method, path, init.body);
    } catch (e) {
      const error = e instanceof Error ? e : new Error(String(e));
      // The SDK's errors carry the API's `status` and `code`.
      const fields: Record<string, Raw> = Object.fromEntries(Object.entries(error));

      throw new ApiError(num(fields.status) ?? 400, text(fields.code) ?? "error", error.message);
    }
  });

  return b;
}
