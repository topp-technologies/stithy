import { useQuery } from "@tanstack/react-query";

import type { AgentSession } from "./api";
import { useMultiUser } from "./system";
import { sessionsQuery } from "./queries";
import { useUserName } from "./users";

/**
 * A short, readable name for a model id: "claude-opus-5-5" → "Opus 5.5",
 * "claude-sonnet-4-5-20250929" → "Sonnet 4.5", "moonshotai/kimi-k2.6" → "kimi-k2.6".
 */
export function modelName(id: string): string {
  const claude = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?$/.exec(id);

  if (claude) {
    const [, family = "", major, minor] = claude;

    return `${capitalize(family)} ${major}${minor ? `.${minor}` : ""}`;
  }

  // The alias that plans with Opus and works with Sonnet, named as in the model picker.
  if (id === "opusplan") return "Opus for planning, Sonnet otherwise";

  if (/^[a-z]+$/.test(id)) return capitalize(id);

  return id.slice(id.lastIndexOf("/") + 1);
}

const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/**
 * The model in a short label: "Haiku" for claude-haiku-5-5 and for the alias "haiku" alike. A
 * session started with an alias learns its full model only once it answers; with the version,
 * one label said "Haiku" and the next "Haiku 5.5" for the same model.
 */
export function shortModelName(id: string): string {
  const claude = /^claude-([a-z]+)-\d/.exec(id);

  return claude ? capitalize(claude[1]!) : modelName(id);
}

/** "claude · Opus", or just the harness while the model isn't known. */
export function harnessAndModel(s: Pick<AgentSession, "harness" | "model"> & { agent?: string | null; role?: string | null }): string {
  const base = s.model ? `${s.harness} · ${shortModelName(s.model)}` : s.harness;

  return [s.role, s.agent, base].filter(Boolean).join(" · ");
}

/** Who started a session when it wasn't a person, e.g. automation “Nightly”. */
export function starterName(startedBy: string) {
  const automation = /^automation:(.*)$/.exec(startedBy);

  return automation ? `automation “${automation[1]}”` : startedBy;
}

/**
 * Who started an agent, where that says something: an automation always, a
 * person only on a server where several sign in.
 */
export function useStarter() {
  const several = useMultiUser();

  return (startedBy: string | null | undefined) =>
    startedBy && (several || startedBy.startsWith("automation:")) ? starterName(startedBy) : null;
}

/**
 * Names the author of a document or activity entry: "user:anna" → "Anna Berg" (their display name),
 * "agent:#3" → "agent #3 (Opus)" when that session's model is known.
 */
export function useActorName(projectId: string) {
  const sessions = useQuery(sessionsQuery(projectId));
  const userName = useUserName();
  // Where one person signs in, whoever did it was them.
  const several = useMultiUser();

  return (actor: string) => {
    const agent = /^agent:#(\d+)$/.exec(actor);

    if (actor.startsWith("user:")) return several ? userName(actor.slice(5)) : "you";

    if (!agent) {
      const imported = /^import:(.*)$/.exec(actor);

      if (imported) return `${imported[1]} import`;
      // A comment's author on the tracker.
      const tracker = /^tracker:(.*)$/.exec(actor);

      if (tracker) return `${tracker[1]} on the issue`;
      // An automation acting by itself (a service account).
      const automation = /^automation:(.*)$/.exec(actor);

      if (automation) return starterName(actor);

      return actor.replace(/^agent:/, "agent ");
    }

    const session = sessions.data?.sessions.find((s) => s.number === Number(agent[1]));

    return session?.model ? `agent #${agent[1]} (${shortModelName(session.model)})` : `agent #${agent[1]}`;
  };
}
