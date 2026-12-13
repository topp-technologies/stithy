import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ShieldAlert, ShieldCheck } from "lucide-react";

import { api, type ProjectSandbox as Settings } from "../api";
import { systemQuery } from "../queries";
import { Button, ErrorText, Field, Textarea } from "./ui";

/** A project's sandbox: on or off, and what more of the home folder agents may see or change. */
export function ProjectSandbox({ projectId, canEdit }: { projectId: string; canEdit: boolean }) {
  const qc = useQueryClient();
  const system = useQuery(systemQuery);
  const current = useQuery({ queryKey: ["sandbox", projectId], queryFn: () => api<Settings>(`/projects/${projectId}/sandbox`) });

  const save = useMutation({
    mutationFn: (body: Settings) => api<Settings>(`/projects/${projectId}/sandbox`, { method: "PUT", body }),
    onSuccess: (saved) => qc.setQueryData(["sandbox", projectId], saved),
  });

  const [draft, setDraft] = useState<{ enabled: boolean; read: string; write: string } | null>(null);
  useEffect(() => {
    if (current.data && !draft)
      setDraft({ enabled: current.data.enabled, read: current.data.home_read.join("\n"), write: current.data.home_write.join("\n") });
  }, [current.data, draft]);
  const globalOff = system.data && !system.data.sandbox.enabled;

  if (!draft) return <ErrorText error={current.error} />;
  const lines = (text: string) => text.split("\n").map((l) => l.trim()).filter(Boolean);

  const changed =
    draft.enabled !== current.data?.enabled ||
    lines(draft.read).join("\n") !== current.data?.home_read.join("\n") ||
    lines(draft.write).join("\n") !== current.data?.home_write.join("\n");

  return (
    <form
      aria-label="Sandbox"
      className="flex flex-col gap-3 rounded-xl border border-line bg-surface p-4"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate({ enabled: draft.enabled, home_read: lines(draft.read), home_write: lines(draft.write) });
      }}
    >
      {globalOff ? (
        <p className="text-[12.5px] text-waiting">The sandbox is off for the whole server (daemon config), so these settings have no effect.</p>
      ) : null}
      <label className="flex items-start gap-2.5">
        <input
          id="sandbox-enabled"
          type="checkbox"
          checked={draft.enabled}
          disabled={!canEdit}
          onChange={(e) => setDraft({ ...draft, enabled: e.target.checked })}
          className="mt-1 size-4 accent-accent"
        />
        <span>
          Run this project's agents in a sandbox
          <span className="block text-[12px] text-subtle">
            They can change only their worktree and their harness's settings; your home folder and other projects are hidden.
          </span>
        </span>
      </label>
      {draft.enabled ? (
        <p className="flex items-center gap-1.5 text-[12.5px] text-done">
          <ShieldCheck size={14} aria-hidden="true" /> Sandboxed
        </p>
      ) : (
        <p role="alert" className="flex items-start gap-1.5 text-[12.5px] text-waiting">
          <ShieldAlert size={14} className="mt-0.5 shrink-0" aria-hidden="true" />
          Not sandboxed: agents can change any file and read everything their account can, ~/.ssh and other projects included.
        </p>
      )}
      {draft.enabled && (
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Also readable, from the home folder" htmlFor="sandbox-read" hint="One path per line, e.g. .ssh to push, .config/gh for GitHub.">
            <Textarea
              id="sandbox-read"
              rows={3}
              disabled={!canEdit}
              value={draft.read}
              onChange={(e) => setDraft({ ...draft, read: e.target.value })}
              className="font-mono text-[12.5px]"
              placeholder=".ssh"
            />
          </Field>
          <Field label="Also changeable, from the home folder" htmlFor="sandbox-write" hint="E.g. .cache, to keep build caches between sessions.">
            <Textarea
              id="sandbox-write"
              rows={3}
              disabled={!canEdit}
              value={draft.write}
              onChange={(e) => setDraft({ ...draft, write: e.target.value })}
              className="font-mono text-[12.5px]"
              placeholder=".cache"
            />
          </Field>
        </div>
      )}
      <ErrorText error={save.error} />
      {canEdit && (
        <div className="flex items-center justify-end gap-3">
          <span className="text-[12px] text-subtle">Applies to agents started or resumed from now on.</span>
          <Button type="submit" variant="primary" disabled={!changed || save.isPending}>
            Save
          </Button>
        </div>
      )}
    </form>
  );
}
