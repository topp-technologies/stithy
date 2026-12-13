import clsx from "clsx";
import { useQuery } from "@tanstack/react-query";

import type { AgentSession } from "../api";
import { harnessDescriptor } from "../harnessCatalog";
import { chatQuery, useAnswerPermission } from "../queries";

/** Whether the session's agent talks to Stithy over the Agent Client Protocol, without a terminal. */
export function hasNoTerminal(s: Pick<AgentSession, "chat">): boolean {
  return s.chat;
}

/**
 * Harnesses that ask permission on screen (Claude Code) report the prompts as "Permission: <tool and input>";
 * so does Stithy for an agent without a terminal, which asks it over the protocol.
 */
export function asksPermission(s: Pick<AgentSession, "harness" | "state" | "activity" | "chat">): boolean {
  return (s.chat || !!harnessDescriptor(s.harness)?.permission_prompts) && s.state === "waiting" && !!s.activity?.startsWith("Permission:");
}

/** A chat's agent asks the person with its own question tool and waits on the answers. */
export function asksQuestions(s: Pick<AgentSession, "state" | "activity" | "chat">): boolean {
  return s.chat && s.state === "waiting" && !!s.activity?.startsWith("Asks:");
}

/**
 * Allow or deny a permission prompt from outside the terminal. For Claude
 * Code the daemon presses Enter (the highlighted "Yes") or Escape ("No");
 * an agent without a terminal gets its first option that allows (or
 * rejects) once.
 */
export function PermissionButtons({ session, compact = false }: { session: AgentSession; compact?: boolean }) {
  const answer = useAnswerPermission();
  const busy = answer.isPending;
  const reply = (allow: boolean) => answer.mutate({ id: session.id, allow });

  return (
    <span className="relative z-10 flex shrink-0 items-center gap-1.5">
      {answer.error && (
        <span role="alert" className="max-w-48 text-[11px] text-danger">
          {answer.error.message}
        </span>
      )}
      <button
        type="button"
        disabled={busy}
        onClick={() => reply(true)}
        className={clsx(
          "flex items-center rounded-md bg-accent px-3 font-bold text-on-accent hover:brightness-110 disabled:opacity-50",
          compact ? "min-h-8 text-[13px] max-sm:min-h-11" : "min-h-9 max-sm:min-h-11",
        )}
      >
        Allow once
      </button>
      <button
        type="button"
        disabled={busy}
        onClick={() => reply(false)}
        className={clsx(
          "flex items-center rounded-md border border-[#5a3418] px-3 text-[#ffd58a] hover:bg-[#33230f] disabled:opacity-50",
          compact ? "min-h-8 text-[13px] max-sm:min-h-11" : "min-h-9 max-sm:min-h-11",
        )}
      >
        Deny
      </button>
    </span>
  );
}

/** The options an agent without a terminal offers for its permission request, as it names them. */
export function PermissionChoices({ session }: { session: AgentSession }) {
  const chat = useQuery(chatQuery(session.id, undefined, true));
  const answer = useAnswerPermission();
  const options = chat.data?.permission?.options;

  if (!options?.length) return <PermissionButtons session={session} />;

  return (
    <span role="group" aria-label="Answer the agent" className="relative z-10 flex flex-wrap items-center gap-1.5">
      {answer.error && (
        <span role="alert" className="max-w-48 text-[11px] text-danger">
          {answer.error.message}
        </span>
      )}
      {options.map((o) => {
        const allows = o.kind === "allow_once" || o.kind === "allow_always";

        return (
          <button
            key={o.optionId}
            type="button"
            disabled={answer.isPending}
            onClick={() => answer.mutate({ id: session.id, allow: allows, option: o.optionId })}
            className={clsx(
              "flex min-h-9 items-center rounded-md px-3 disabled:opacity-50 max-sm:min-h-11",
              o.kind === "allow_once"
                ? "bg-accent font-bold text-on-accent hover:brightness-110"
                : allows
                  ? "border border-accent text-[#ffb98a] hover:bg-accent-soft"
                  : "border border-[#5a3418] text-[#ffd58a] hover:bg-[#33230f]",
            )}
          >
            {o.name}
          </button>
        );
      })}
    </span>
  );
}
