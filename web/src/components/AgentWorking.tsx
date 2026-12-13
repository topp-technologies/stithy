import type { AgentSession } from "../api";

/**
 * Above a chat's prompt while its agent works: moving dots and what it is
 * doing right now, so a long turn doesn't look like nothing happens.
 */
export function AgentWorking({ session, who = "The agent" }: { session: Pick<AgentSession, "state" | "activity"> | null | undefined; who?: string }) {
  if (session?.state !== "working" && session?.state !== "starting") return null;
  const doing = session.state === "starting" ? `${who} is starting` : session.activity || `${who} is working`;

  return (
    <p role="status" aria-label={`${who} is working`} className="flex min-w-0 items-center gap-2 px-1 text-[12.5px] text-muted">
      <span aria-hidden="true" className="flex shrink-0 gap-1">
        {[0, 150, 300].map((delay) => (
          <span key={delay} className="size-1.5 animate-bounce rounded-full bg-accent" style={{ animationDelay: `${delay}ms` }} />
        ))}
      </span>
      <span className="min-w-0 truncate font-mono text-[12px] text-[#cfa98a]">{doing}</span>
    </p>
  );
}
