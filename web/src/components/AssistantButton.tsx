import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Sparkles } from "lucide-react";

import { assistantQuery } from "../queries";

/**
 * Opens the board assistant from any page of the project, at its bottom
 * right; shows whether it works, needs you or has a proposal. `onOpen`: it
 * opens beside the page (wide screens), else on its own page.
 */
export function AssistantButton({ projectId, onOpen, inBar, open }: { projectId: string; onOpen?: () => void; /** In the top bar, not over the page. */ inBar?: boolean; /** Its panel is open beside the page. */ open?: boolean }) {
  const view = useQuery(assistantQuery(projectId));
  const session = view.data?.session;
  const state = session && session.state !== "exited" ? session.state : null;
  const proposal = !!view.data?.proposal;
  const note = state === "waiting" ? "needs you" : proposal ? "proposal" : state === "working" || state === "starting" ? "working" : null;

  const className = clsx(
    inBar
      ? "flex h-9 shrink-0 items-center gap-2 rounded-md border px-3 text-[13px] hover:border-accent"
      : "absolute right-4 bottom-4 z-20 flex h-11 items-center gap-2 rounded-full border bg-surface px-4 font-medium shadow-[0_6px_24px_#0008] hover:border-accent max-sm:min-w-11 max-sm:justify-center max-sm:px-3",
    open ? "border-accent bg-accent-soft text-[#ffb98a]" : note === "needs you" || proposal ? "border-accent" : inBar ? "border-line text-fg-2" : "border-line-strong",
  );

  const content = (
    <>
      <Sparkles size={16} className="text-accent" aria-hidden="true" />
      {/* On a phone the icon alone: the button covered a card's text; in a narrow bar too. */}
      <span className={inBar ? "max-xl:sr-only" : "max-sm:sr-only"}>Assistant</span>
      {note && (
        <span className={clsx("rounded-full px-1.5 text-[11px] leading-[18px]", note === "working" ? "bg-surface-2 text-muted" : "bg-accent-soft text-[#ffb98a]")}>
          {note}
        </span>
      )}
    </>
  );

  return onOpen ? (
    <button type="button" onClick={onOpen} aria-pressed={open} title="Ask the board assistant" className={className}>
      {content}
    </button>
  ) : (
    <Link to="/p/$projectId/assistant" params={{ projectId }} title="Ask the board assistant" className={className}>
      {content}
    </Link>
  );
}
