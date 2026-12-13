import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { UserRound } from "lucide-react";

import type { Person, Task } from "../api";
import { sessionQuery } from "../auth";
import { useMultiUser } from "../system";
import { peopleQuery, useAssignTask } from "../queries";
import { displayName } from "../users";
import { Avatar } from "./Avatar";
import { Dropdown } from "./Dropdown";
import { ErrorText } from "./ui";

const NOBODY = "";

/**
 * The project's people, when there are several to assign tasks to; null
 * otherwise, and on a server where one person signs in: nothing about
 * assigning shows then.
 */
export function usePeople(projectId: string): Person[] | null {
  const several = useMultiUser();
  const people = useQuery({ ...peopleQuery(projectId), enabled: several }).data;

  return several && people && people.length > 1 ? people : null;
}

/** A filter by assignee: everyone's tasks (""), yours ("me"), a person's (their id), or nobody's. */
export const ANYONE = "";
export const UNASSIGNED = "nobody";

export function assignedTo(t: Task, who: string, me: string | undefined): boolean {
  if (who === ANYONE) return true;

  if (who === UNASSIGNED) return !t.assignee_id;

  return t.assignee_id === (who === "me" ? me : who);
}

/** The choices of the person filter: everyone, you, the others, nobody. */
export function personFilterOptions(people: Person[], me: string | undefined) {
  return [
    { value: ANYONE, label: "Everyone" },
    { value: "me", label: "My tasks" },
    ...people.flatMap((p) => (p.id === me ? [] : [{ value: p.id, label: displayName(p), description: p.display_name ? p.username : undefined }])),
    { value: UNASSIGNED, label: "Nobody" },
  ];
}

/** The filter's value in words, for its button. */
export function personFilterName(people: Person[], who: string): string {
  if (who === ANYONE) return "everyone";

  if (who === "me") return "my tasks";

  if (who === UNASSIGNED) return "nobody";

  const p = people.find((x) => x.id === who);

  return p ? displayName(p) : "everyone";
}

/** "Me" first, then the others, then nobody. */
export function assigneeOptions(people: Person[], me: string | undefined) {
  const mine = people.find((p) => p.id === me);
  const others = people.filter((p) => p.id !== me);

  return [
    ...(mine ? [{ value: mine.id, label: `Me (${displayName(mine)})` }] : []),
    ...others.map((p) => ({ value: p.id, label: displayName(p), description: p.display_name ? p.username : undefined })),
    { value: NOBODY, label: "Nobody" },
  ];
}

/** Who a task is assigned to, and a list to change it; nothing with one person. */
export function AssigneePicker({ task, className, compact = false }: { task: Task; className?: string; compact?: boolean }) {
  const people = usePeople(task.project_id);
  const me = useQuery(sessionQuery).data?.user.id;
  const assign = useAssignTask();

  if (!people) return null;
  const who = people.find((p) => p.id === task.assignee_id);

  return (
    <div className={clsx("flex min-w-0 flex-col gap-1", className)}>
      <Dropdown
        value={task.assignee_id ?? NOBODY}
        options={assigneeOptions(people, me)}
        onChange={(v) => assign.mutate({ id: task.id, userId: v || null })}
        disabled={assign.isPending}
        heading="Assign to"
        aria-label={who ? `Assigned to ${displayName(who)}` : "Assign"}
        title={who ? `Assigned to ${displayName(who)}` : "Assign the task to someone"}
        className={clsx(
          "flex min-w-0 items-center rounded-full text-[12.5px] text-fg-2 disabled:opacity-60",
          // Compact (a phone's header): the avatar alone, a full tap target.
          compact
            ? "size-10 justify-center"
            : "h-8 max-w-48 gap-1.5 border border-line-strong py-0.5 pr-2.5 pl-0.5 hover:border-muted max-sm:h-10",
        )}
      >
        {who ? (
          <>
            <Avatar user={who} className={compact ? "size-8 text-[11px]" : "size-6 text-[10px]"} />
            {!compact && <span className="truncate">{task.assignee_id === me ? "Me" : displayName(who)}</span>}
          </>
        ) : (
          <>
            <span
              className={clsx(
                "flex items-center justify-center rounded-full border border-dashed border-line-strong text-subtle",
                compact ? "size-8" : "size-6",
              )}
            >
              <UserRound size={compact ? 15 : 13} aria-hidden="true" />
            </span>
            {!compact && <span className="text-muted">Assign</span>}
          </>
        )}
      </Dropdown>
      <ErrorText error={assign.error} />
    </div>
  );
}

/** The assignee's initials on a card; nothing when unassigned or alone. */
export function AssigneeBadge({ people, task }: { people: Person[] | null; task: Task }) {
  const who = people?.find((p) => p.id === task.assignee_id);

  if (!who) return null;

  return (
    <span title={`Assigned to ${displayName(who)}`} className="flex shrink-0">
      {/* No taller than the card's top line. */}
      <Avatar user={who} className="size-4 text-[8px]" />
      <span className="sr-only">Assigned to {displayName(who)}</span>
    </span>
  );
}
