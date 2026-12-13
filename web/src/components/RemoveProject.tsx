import { useQuery } from "@tanstack/react-query";

import type { ProjectView } from "../api";
import { sessionsQuery } from "../queries";
import { ConfirmDelete, sessionsLine } from "./ConfirmDelete";

/** Removing a project takes its tasks and sessions; the files stay. */
export function RemoveProject({
  project,
  tasks,
  pending,
  error,
  onConfirm,
  onClose,
}: {
  project: ProjectView;
  tasks: number;
  pending: boolean;
  error: Error | null;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const sessions = useQuery(sessionsQuery(project.id));

  const goes = [
    tasks > 0 ? (tasks === 1 ? "its task" : `its ${tasks} tasks`) : null,
    sessionsLine(sessions.data?.sessions ?? []),
    "its workflow, library and import settings",
  ].filter((x) => x !== null);

  return (
    <ConfirmDelete
      open
      title={`Remove ${project.name} from Stithy?`}
      goes={goes}
      stays="Its files, branches and worktrees on disk are kept."
      confirm="Remove project"
      pending={pending}
      error={error}
      onConfirm={onConfirm}
      onClose={onClose}
    />
  );
}
