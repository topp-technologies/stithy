import { useEffect, useRef, useState, type MutableRefObject } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import "@xterm/xterm/css/xterm.css";

import { api, type AgentSession } from "../api";
import { useScrollFade } from "../scrollFade";
import { Button } from "./ui";

type Status = "connecting" | "open" | "disconnected" | "ended";

const theme = {
  background: "#0d0c0a",
  foreground: "#cfc6b8",
  cursor: "#ece6dc",
  selectionBackground: "#5a3418",
  black: "#1d1a16",
  brightBlack: "#5d554b",
  red: "#ff8a80",
  brightRed: "#f2a7a7",
  green: "#6fcf8a",
  brightGreen: "#9be3be",
  yellow: "#ffc53d",
  brightYellow: "#f5d59a",
  blue: "#7aa7c7",
  brightBlue: "#9cc6e6",
  magenta: "#c49bff",
  brightMagenta: "#ddc4ff",
  cyan: "#5fd4d4",
  brightCyan: "#a3eaea",
  white: "#cfc6b8",
  brightWhite: "#ffffff",
};

/**
 * xterm.js attached to a terminal (an agent's, or one opened on a task) over
 * a WebSocket. `sendRef` lets the surrounding UI (phone key bar) inject input.
 */
export function TerminalView({
  sessionId,
  path,
  isEnded,
  endedText = "The session ended.",
  onEnded,
  sendRef,
  ctrlRef,
}: {
  /** An agent's terminal; or `path` and `isEnded` for another one. */
  sessionId?: string;
  /** The WebSocket's path under /api, e.g. `/tasks/…/terminals/…/ws`. */
  path?: string;
  /** Whether the terminal ended, asked when the connection drops. */
  isEnded?: () => Promise<boolean>;
  endedText?: string;
  /** Told once the terminal ended. */
  onEnded?: () => void;
  sendRef: MutableRefObject<((data: string) => void) | null>;
  /** When true, the next typed character is sent as Ctrl+character. */
  ctrlRef: MutableRefObject<{ armed: boolean; onUsed: () => void }>;
}) {
  const container = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState<Status>("connecting");
  const [attempt, setAttempt] = useState(0);
  // Failed connections in a row, for the pause before the next try.
  const failures = useRef(0);

  // A dropped connection comes back by itself: after a pause that grows with
  // each failure, and right away when the tab is shown again or the network
  // returns (phones drop sockets when they sleep).
  const ended = useRef(onEnded);
  ended.current = onEnded;
  useEffect(() => {
    if (status === "ended") ended.current?.();
  }, [status]);

  useEffect(() => {
    if (status !== "disconnected") return;
    const retry = () => setAttempt((n) => n + 1);
    const onVisible = () => document.visibilityState === "visible" && retry();
    const timer = setTimeout(onVisible, Math.min(30_000, 2_000 * 2 ** failures.current));
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("online", retry);

    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("online", retry);
    };
  }, [status]);

  useEffect(() => {
    const el = container.current;

    if (!el) return;
    let cleanup: (() => void) | undefined;
    let cancelled = false;
    // xterm measures glyphs once; the web font must be ready first.
    void Promise.all([document.fonts.load('13px "JetBrains Mono Variable"'), document.fonts.load('13px "Noto Sans Symbols 2"', "⏸⏵⠋"), document.fonts.load('13px "Noto Sans Symbols"', "⎿")])
      .catch(() => undefined)
      .then(() => {
        if (!cancelled) cleanup = start(el);
      });

    return () => {
      cancelled = true;
      cleanup?.();
    };
  }, [sessionId, path, attempt, sendRef, ctrlRef]);

  function start(el: HTMLDivElement): () => void {
    const phone = window.matchMedia("(max-width: 639px)").matches;

    const term = new Terminal({
      fontFamily: '"JetBrains Mono Variable", "Noto Sans Symbols 2", "Noto Sans Symbols", ui-monospace, monospace',
      fontSize: phone ? 11 : 13,
      lineHeight: 1.15,
      theme,
      cursorBlink: true,
      allowProposedApi: true,
      // tmux keeps the scrollback; the mouse wheel scrolls it there.
      scrollback: 0,
      macOptionIsMeta: true,
    });

    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon());
    term.open(el);

    // Phones draw with the DOM: WebGL there showed nothing until the next
    // output (what a shell's prompt is waiting for), and the screen is small.
    if (!phone) {
      try {
        term.loadAddon(new WebglAddon());
      } catch {
        // Canvas fallback is fine.
      }
    }

    fit.fit();

    const encoder = new TextEncoder();
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    const wsPath = path ?? `/sessions/${sessionId}/terminal`;
    const ws = new WebSocket(`${proto}//${location.host}/api${wsPath}?cols=${term.cols}&rows=${term.rows}`);
    ws.binaryType = "arraybuffer";
    setStatus("connecting");

    const send = (data: string) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(encoder.encode(data));
    };

    sendRef.current = (data) => {
      send(data);
      term.focus();
    };

    // Events of a connection given up on (switched session, retry) don't count.
    let current = true;
    ws.onopen = () => {
      if (!current) return;
      failures.current = 0;
      setStatus("open");

      if (!phone) term.focus();
    };

    ws.onmessage = (e) => e.data instanceof ArrayBuffer && term.write(new Uint8Array(e.data));
    ws.onclose = (e) => {
      if (!current) return;

      if (e.code === 4000) return setStatus("ended");
      failures.current += 1;
      setStatus("disconnected");
      // The terminal refuses sessions that stopped meanwhile: say so instead of retrying.
      const ended = isEnded ?? (() => api<AgentSession>(`/sessions/${sessionId}`).then((s) => s.state === "exited"));
      ended().then(
        (yes) => current && yes && setStatus("ended"),
        () => {},
      );
    };

    const onData = term.onData((data) => {
      const ctrl = ctrlRef.current;

      if (ctrl.armed && data.length === 1 && /[a-z@[\\\]^_]/i.test(data)) {
        ctrl.onUsed();
        send(String.fromCharCode(data.toUpperCase().charCodeAt(0) & 0x1f));

        return;
      }

      send(data);
    });

    const onResize = term.onResize(({ cols, rows }) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "resize", cols, rows }));
    });

    const observer = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        // Element hidden; ignore.
      }
    });

    observer.observe(el);

    const stopSwipe = swipeToScroll(el, term, (lines, col, row, start) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "scroll", lines, col, row, start }));
    });

    return () => {
      current = false;
      stopSwipe();
      observer.disconnect();
      onData.dispose();
      onResize.dispose();
      sendRef.current = null;
      ws.close();
      term.dispose();
    };
  }

  return (
    <div className="relative h-full min-h-0 overflow-hidden rounded-lg border border-[#3a332a] bg-[#0d0c0a] p-2">
      {/* Touch gestures belong to the terminal (swiping scrolls its history), so
          the browser doesn't also pull to refresh or pan the page. */}
      <div ref={container} className="h-full w-full touch-none" />
      {status !== "open" && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-[#0d0c0a]/85 text-muted">
          {status === "connecting" && <p>Connecting…</p>}
          {status === "ended" && <p>{endedText}</p>}
          {status === "disconnected" && (
            <>
              <p>Disconnected from the terminal. Reconnecting…</p>
              <Button onClick={() => setAttempt((n) => n + 1)}>Reconnect now</Button>
            </>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * Phones have no mouse wheel: a vertical swipe on the terminal scrolls it
 * line by line as the finger moves, and a flick keeps going, slowing down.
 * The daemon turns the lines into wheel events for what runs in the
 * terminal (tmux's history, or a full-screen agent). A tap still focuses
 * the terminal.
 */
function swipeToScroll(
  el: HTMLElement,
  term: Terminal,
  /** `start`: the swipe's first lines, so the daemon looks again at what runs in the terminal. */
  scrollLines: (lines: number, col: number, row: number, start: boolean) => void,
): () => void {
  let lastY = 0;
  let startY = 0;
  let swiping = false;
  // Distance not yet sent as whole lines, in pixels.
  let pending = 0;
  // Nothing sent yet in this swipe.
  let fresh = true;
  // Recent finger positions, for the speed at release.
  let track: { y: number; t: number }[] = [];
  let glide = 0;
  let x = 0;
  let y = 0;

  const scroll = (dy: number) => {
    pending += dy;
    const size = el.clientHeight / term.rows;
    const lines = Math.trunc(pending / size);

    if (!lines) return;
    pending -= lines * size;
    const r = el.getBoundingClientRect();
    const col = Math.min(term.cols, Math.max(1, Math.floor(((x - r.left) / r.width) * term.cols) + 1));
    const row = Math.min(term.rows, Math.max(1, Math.floor(((y - r.top) / r.height) * term.rows) + 1));
    // Finger down: earlier lines come into view.
    scrollLines(lines, col, row, fresh);
    fresh = false;
  };

  const stopGlide = () => {
    cancelAnimationFrame(glide);
    glide = 0;
  };

  const onStart = (e: TouchEvent) => {
    stopGlide();
    swiping = false;
    pending = 0;
    fresh = true;
    const touch = e.touches[0];

    if (e.touches.length !== 1 || !touch) return;
    startY = lastY = touch.clientY;
    track = [{ y: touch.clientY, t: e.timeStamp }];
  };

  const onMove = (e: TouchEvent) => {
    const touch = e.touches[0];

    if (e.touches.length !== 1 || !touch) return;

    if (!swiping && Math.abs(touch.clientY - startY) < 8) return;
    swiping = true;
    e.preventDefault();
    e.stopPropagation();
    x = touch.clientX;
    y = touch.clientY;
    scroll(touch.clientY - lastY);
    lastY = touch.clientY;
    track.push({ y: touch.clientY, t: e.timeStamp });
    track = track.filter((p) => e.timeStamp - p.t < 100);
  };

  const onEnd = (e: TouchEvent) => {
    if (!swiping) return;
    // A swipe isn't a tap: don't focus the terminal (and open the keyboard).
    e.preventDefault();
    e.stopPropagation();
    swiping = false;
    const first = track[0];
    const last = track[track.length - 1];

    if (!first || !last || last.t - first.t < 10) return;
    // Keep going at the release speed (px/ms), slowing down like a native list.
    let speed = (last.y - first.y) / (last.t - first.t);

    if (Math.abs(speed) < 0.2) return;
    let then = performance.now();

    const frame = (now: number) => {
      const dt = Math.min(now - then, 50);
      then = now;
      scroll(speed * dt);
      speed *= Math.pow(0.995, dt);
      glide = Math.abs(speed) > 0.05 ? requestAnimationFrame(frame) : 0;
    };

    glide = requestAnimationFrame(frame);
  };

  const options = { capture: true, passive: false };
  el.addEventListener("touchstart", onStart, options);
  el.addEventListener("touchmove", onMove, options);
  el.addEventListener("touchend", onEnd, options);

  return () => {
    stopGlide();
    el.removeEventListener("touchstart", onStart, options);
    el.removeEventListener("touchmove", onMove, options);
    el.removeEventListener("touchend", onEnd, options);
  };
}

const keys: { label: string; seq: string; aria?: string }[] = [
  { label: "Esc", seq: "\x1b" },
  { label: "Tab", seq: "\t" },
  { label: "⇧Tab", seq: "\x1b[Z", aria: "Shift Tab" },
  { label: "↑", seq: "\x1b[A", aria: "Arrow up" },
  { label: "↓", seq: "\x1b[B", aria: "Arrow down" },
  { label: "←", seq: "\x1b[D", aria: "Arrow left" },
  { label: "→", seq: "\x1b[C", aria: "Arrow right" },
  { label: "⏎", seq: "\r", aria: "Enter" },
  { label: "^C", seq: "\x03", aria: "Control C" },
];

/** Keys phones lack, for driving terminal UIs. */
export function KeyBar({
  send,
  ctrlArmed,
  onToggleCtrl,
}: {
  send: (seq: string) => void;
  ctrlArmed: boolean;
  onToggleCtrl: () => void;
}) {
  const key = "min-h-10 min-w-11 shrink-0 rounded-lg border border-line-strong bg-surface px-2.5 font-mono text-[12px] text-fg-2 active:bg-surface-2";
  // The edges fade while more keys are off-screen, so it reads as scrollable.
  const bar = useScrollFade<HTMLDivElement>();

  return (
    <div
      ref={bar.ref}
      onScroll={bar.onScroll}
      className={`flex gap-1.5 overflow-x-auto pb-1 ${bar.fade}`}
      role="toolbar"
      aria-label="Terminal keys"
    >
      <button
        type="button"
        className={`${key} ${ctrlArmed ? "!border-accent !text-accent" : ""}`}
        aria-pressed={ctrlArmed}
        onPointerDown={(e) => e.preventDefault()}
        onClick={onToggleCtrl}
      >
        Ctrl
      </button>
      {keys.map((k) => (
        <button
          key={k.label}
          type="button"
          className={key}
          aria-label={k.aria}
          // Keep focus (and the phone keyboard) where it is.
          onPointerDown={(e) => e.preventDefault()}
          onClick={() => send(k.seq)}
        >
          {k.label}
        </button>
      ))}
    </div>
  );
}
