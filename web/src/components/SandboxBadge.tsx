import { ShieldCheck, ShieldOff } from "lucide-react";

import type { AgentSession } from "../api";

/** What the agent may touch, and why it isn't sandboxed when it isn't. */
export function sandboxNote(session: Pick<AgentSession, "sandboxed" | "unsandboxed">): string {
  if (session.sandboxed) return "Sandboxed: it can change only its worktree; your home folder and other projects are hidden.";
  const open = "It can change any file and read everything its account can.";

  switch (session.unsandboxed) {
    case "server":
      return `Not sandboxed: the server's config turns the sandbox off. ${open}`;
    case "project":
      return `Not sandboxed: the project's settings turn the sandbox off. ${open}`;
    case "agent":
      return `Not sandboxed: its library agent is never sandboxed. ${open}`;
    case "unavailable":
      return `Not sandboxed: bubblewrap isn't working on this machine (Settings → System). ${open}`;
    default:
      return `Not sandboxed: it was started before the sandbox; resume it to sandbox it. ${open}`;
  }
}

/** Why, in a few words, for the session's details. */
export function sandboxReason(session: Pick<AgentSession, "sandboxed" | "unsandboxed">): string | null {
  if (session.sandboxed) return null;

  switch (session.unsandboxed) {
    case "server":
      return "off in the server's config";
    case "project":
      return "off for this project";
    case "agent":
      return "its agent is never sandboxed";
    case "unavailable":
      return "bubblewrap isn't working";
    default:
      return "started before the sandbox";
  }
}

/** In the session header: a quiet shield when sandboxed, an amber one when not; why on hover. */
export function SandboxBadge({ session }: { session: Pick<AgentSession, "sandboxed" | "unsandboxed"> }) {
  const note = sandboxNote(session);

  if (session.sandboxed) {
    return (
      <span title={note} className="inline-flex shrink-0 items-center gap-1 text-[11.5px] text-subtle">
        <ShieldCheck aria-hidden className="size-3.5" />
        {/* Said, not only shown: a bare shield left people guessing. */}
        <span className="max-sm:sr-only">Sandboxed</span>
      </span>
    );
  }

  return (
    <span
      title={note}
      className="inline-flex shrink-0 items-center gap-1 rounded-full bg-waiting-soft px-1.5 py-0.5 text-[11.5px] text-waiting"
    >
      <ShieldOff aria-hidden className="size-3.5" />
      <span className="max-sm:sr-only">Not sandboxed</span>
    </span>
  );
}
