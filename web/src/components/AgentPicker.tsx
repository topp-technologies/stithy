import { useQuery } from "@tanstack/react-query";

import type { AgentSpec, LibraryItemView } from "../api";
import { libraryQuery } from "../queries";
import { Select } from "./ui";
import { harnessName } from "../harness";

export type LibraryAgent = LibraryItemView;

/** The library agents sessions in the project can run as (a project's own replaces a global one of the same name). */
export function useLibraryAgents(projectId?: string): LibraryAgent[] {
  const items = useQuery(libraryQuery(projectId)).data ?? [];

  return items.filter((i) => !(i.overridden && !i.project_id));
}

/** Picks a library agent by name; "" is none. */
export function AgentPicker({
  id,
  projectId,
  value,
  onChange,
  none = "None: the harness as it is",
}: {
  id: string;
  projectId?: string;
  value: string;
  onChange: (name: string, agent: AgentSpec | undefined) => void;
  none?: string;
}) {
  const agents = useLibraryAgents(projectId);
  const known = !value || agents.some((a) => a.name === value);
  // "Missing" only once the library has loaded: before, every name would be.
  const loaded = useQuery(libraryQuery(projectId)).isSuccess;

  return (
    <Select id={id} value={value} onChange={(e) => onChange(e.target.value, agents.find((a) => a.name === e.target.value))}>
      <option value="">{agents.length ? none : `${none} (agents: Settings → Agents)`}</option>
      {agents.map((a) => (
        <option key={a.id} value={a.name}>
          {a.name} · {harnessName(a.harness)}
          {a.access === "read_only" ? " · read only" : ""}
        </option>
      ))}
      {!known && <option value={value}>{value}{loaded ? " (missing)" : ""}</option>}
    </Select>
  );
}

/** One line about an agent, for under a picker. */
export function agentHint(agent: AgentSpec | undefined): string | undefined {
  if (!agent) return undefined;
  const description = agent.description.trim().replace(/([^.!?])$/, "$1.");
  const parts = [description, agent.access === "read_only" ? "Read only: Stithy blocks changes to files." : ""];

  return parts.filter(Boolean).join(" ") || undefined;
}
