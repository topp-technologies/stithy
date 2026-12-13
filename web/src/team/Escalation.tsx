import { useState } from "react";
import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { api } from "@/api";
import { Button, ErrorText, Input } from "@/components/ui";
import type { EscalationSettings } from "@/gen/EscalationSettings";
import type { ProjectEscalation } from "@/gen/ProjectEscalation";

// Escalation: the owners hear about what nobody acted on.

const escalationQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["escalation", projectId],
    queryFn: () => api<ProjectEscalation>(`/projects/${projectId}/escalation`),
  });

/** Project settings: tell the owners when nobody acts within a time. */
export function EscalationSection({ projectId }: { projectId: string }) {
  const qc = useQueryClient();
  const current = useQuery(escalationQuery(projectId));
  const [draft, setDraft] = useState<{ on: boolean; minutes: string } | null>(null);
  const [saved, setSaved] = useState(false);

  const save = useMutation({
    mutationFn: (body: EscalationSettings) =>
      api<ProjectEscalation>(`/projects/${projectId}/escalation`, { method: "PUT", body }),
    onSuccess: (view) => {
      qc.setQueryData(escalationQuery(projectId).queryKey, view);
      setDraft(null);
      setSaved(true);
    },
  });

  const v = current.data;

  if (!v) return <ErrorText error={current.error} />;

  const shown = draft ?? { on: v.settings.after_min !== null, minutes: String(v.settings.after_min ?? 60) };
  const minutes = Number.parseInt(shown.minutes, 10);
  const valid = !shown.on || (Number.isInteger(minutes) && minutes >= 5 && minutes <= 10080);
  const edit = v.can_manage;

  const change = (next: { on: boolean; minutes: string }) => {
    setSaved(false);
    setDraft(next);
  };

  return (
    <form
      aria-label="Escalation"
      onSubmit={(e) => {
        e.preventDefault();

        if (valid) save.mutate({ after_min: shown.on ? minutes : null });
      }}
      className="flex flex-col gap-3 rounded-xl border border-line bg-surface p-4"
    >
      <label className="flex items-start gap-2.5">
        <input
          type="checkbox"
          checked={shown.on}
          disabled={!edit}
          onChange={(e) => change({ ...shown, on: e.target.checked })}
          className="mt-1 size-4 accent-accent"
        />
        <span>
          Tell the owners when nobody acts
          <span className="block text-[12px] text-subtle">
            An agent's question, a task at a person's step, a workflow proposal or an automation waiting for approval:
            when it still waits after this time, the project's owners are told once, and those it was for are reminded. They are
            told by push or email (each person turns these on under Settings → Notifications): without either, they don't hear.
          </span>
        </span>
      </label>
      {shown.on && (
        <label className="flex flex-wrap items-center gap-2 pl-6.5 text-fg-2">
          After
          <Input
            aria-label="Minutes before the owners are told"
            type="number"
            min={5}
            max={10080}
            disabled={!edit}
            value={shown.minutes}
            onChange={(e) => change({ ...shown, minutes: e.target.value })}
            className="!w-24"
          />
          minutes
        </label>
      )}
      {!valid && (
        <p role="status" className="text-[12.5px] text-waiting">
          Between 5 minutes and 7 days (10080 minutes).
        </p>
      )}
      <ErrorText error={save.error} />
      <div className="flex items-center justify-end gap-3">
        {saved && !draft && (
          <span role="status" className="mr-auto text-[12.5px] text-done">
            Saved
          </span>
        )}
        {!edit && <span className="text-[12px] text-subtle">Only the project's owners and admins change this.</span>}
        {edit && (
          <Button type="submit" variant="primary" disabled={!draft || !valid || save.isPending}>
            Save
          </Button>
        )}
      </div>
    </form>
  );
}
