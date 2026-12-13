import { useSyncExternalStore } from "react";

/**
 * Phones put the on-screen keyboard over the page, so the bottom of the
 * layout (the prompt box, the terminal's prompt line) ends up hidden. This
 * sizes and places the app to the area above the keyboard and marks the root
 * with `keyboard-open` while the keyboard is up.
 *
 * Chromium browsers (Chrome, Brave, Edge on Android) report the keyboard
 * through the VirtualKeyboard API: the page asks to handle it itself and
 * gets its size. Elsewhere (iOS) the visual viewport shrinks and pans to the
 * focused field instead.
 *
 * Open any page with `?viewport-debug` to show the measured sizes.
 */

interface VirtualKeyboard extends EventTarget {
  overlaysContent: boolean;
  readonly boundingRect: DOMRect;
}

/** The height above the keyboard (the whole height without one), for components. */
let appHeight = window.innerHeight;
const listeners = new Set<() => void>();

const subscribe = (listener: () => void) => {
  listeners.add(listener);

  return () => void listeners.delete(listener);
};

/** The height the app has above the keyboard, also where the page itself doesn't shrink for it (VirtualKeyboard API). */
export function useAppHeight() {
  return useSyncExternalStore(subscribe, () => appHeight);
}

export function trackVisualViewport() {
  const vv = window.visualViewport;
  // SAFETY: Chromium's VirtualKeyboard API, declared above as far as it's used; undefined elsewhere.
  const keyboard = (navigator as Navigator & { virtualKeyboard?: VirtualKeyboard }).virtualKeyboard;

  if (keyboard) keyboard.overlaysContent = true;
  const root = document.documentElement;
  const debug = showDebug();

  // The tallest visible height seen at the current width: the height without keyboard.
  let width = 0;
  let full = 0;

  const update = () => {
    const visible = vv?.height ?? window.innerHeight;

    if (window.innerWidth !== width) {
      width = window.innerWidth;
      full = 0;
    }

    full = Math.max(full, visible, window.innerHeight);
    const rect = keyboard?.boundingRect;
    // A docked keyboard; a floating one leaves the layout alone.
    const docked = rect && rect.height > 0 && rect.bottom >= window.innerHeight - 1;
    const above = docked ? rect.top : window.innerHeight;
    const height = Math.min(visible, above);
    root.style.setProperty("--app-height", `${height}px`);

    if (height !== appHeight) {
      appHeight = height;

      for (const listener of listeners) listener();
    }

    root.style.setProperty("--app-top", `${vv?.offsetTop ?? 0}px`);
    root.classList.toggle("keyboard-open", height < full * 0.8);

    // iOS scrolls the page to reveal the focused field; the app already follows it.
    if (window.scrollY !== 0) window.scrollTo(0, 0);

    if (debug) {
      debug.textContent =
        `inner ${window.innerHeight} · visual ${vv ? `${Math.round(vv.height)}+${Math.round(vv.offsetTop)}` : "–"} · ` +
        `keyboard ${keyboard ? (rect ? `${Math.round(rect.top)}/${Math.round(rect.height)}` : "0") : "no API"} · app ${Math.round(height)}`;
    }
  };

  vv?.addEventListener("resize", update);
  vv?.addEventListener("scroll", update);
  window.addEventListener("resize", update);
  keyboard?.addEventListener("geometrychange", update);
  update();
}

function showDebug(): HTMLElement | null {
  try {
    if (new URLSearchParams(location.search).has("viewport-debug")) sessionStorage.setItem("viewport-debug", "1");

    if (!sessionStorage.getItem("viewport-debug")) return null;
  } catch {
    return null;
  }

  const el = document.createElement("div");
  el.setAttribute("aria-hidden", "true");
  el.style.cssText =
    "position:fixed;top:0;left:0;right:0;z-index:9999;pointer-events:none;background:#000c;color:#ff7a2f;font:11px monospace;padding:2px 6px";
  document.body.appendChild(el);

  return el;
}
