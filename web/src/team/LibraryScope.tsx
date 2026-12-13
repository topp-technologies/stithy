import { queryOptions, useQuery } from "@tanstack/react-query";
import { api } from "@/api";
import { Select } from "@/components/ui";
import type { TeamEntry } from "@/gen/TeamEntry";
import type { TeamScope } from "@/gen/TeamScope";
import type { UserGroupView } from "@/gen/UserGroupView";

// Who a shared library entry is for.

export const groupsQuery = queryOptions({
  queryKey: ["groups"],
  queryFn: () => api<UserGroupView[]>("/groups"),
});

/** A scope as a select value: "" for everyone, "g:<id>" or "p:<id>". */
export const scopeValue = (s: TeamScope | undefined): string => (s?.group ? `g:${s.group}` : s?.project ? `p:${s.project}` : "");

export const scopeOf = (v: string): TeamScope =>
  v.startsWith("g:") ? { group: v.slice(2) } : v.startsWith("p:") ? { project: v.slice(2) } : {};

/** Everyone, a group the user is in (an admin: any), or this project. */
export function ScopeSelect({
  value,
  onChange,
  projectId,
  projectName,
  admin,
}: {
  value: string;
  onChange: (v: string) => void;
  /** Offers this project's members too. */
  projectId?: string;
  projectName?: string;
  admin?: boolean;
}) {
  const groups = (useQuery(groupsQuery).data ?? []).filter((g) => g.mine || admin);

  return (
    <Select aria-label="Shared with" value={value} onChange={(e) => onChange(e.target.value)}>
      <option value="">Everyone on the server</option>
      {groups.map((g) => (
        <option key={g.id} value={`g:${g.id}`}>
          {`Group: ${g.name}`}
        </option>
      ))}
      {projectId && <option value={`p:${projectId}`}>{projectName ? `This project: ${projectName}` : "This project's members"}</option>}
    </Select>
  );
}

/** The scope of an entry, when it isn't everyone's. */
export function ScopeChip({ entry }: { entry: TeamEntry }) {
  if (!entry.scope.group && !entry.scope.project) return null;

  return (
    <span className="self-start rounded-full border border-line-strong px-2 py-0.5 text-[11.5px] text-muted" title="Who it's shared with">
      {entry.scope.group ? `Group: ${entry.scope_name}` : `Project: ${entry.scope_name}`}
    </span>
  );
}
