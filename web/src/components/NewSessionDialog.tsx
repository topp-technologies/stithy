import { useEffect, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";

import type { AgentSpec, HarnessId, Profile } from "../api";
import { harnessName, preferredHarness, useHarnesses, harnessOf } from "../harness";
import { useStartSession, worktreesQuery } from "../queries";
import { worktreeLabel } from "../worktree";
import { AgentPicker, agentHint } from "./AgentPicker";
import { AttachButton, AttachmentList, useAttachments } from "./Attachments";
import { Dialog, DialogFooter } from "./Dialog";
import { ModelPicker } from "./ModelPicker";
import { ModeSelect, RunsAsSelect } from "./ModePicker";
import { startsAsChat } from "../modes";
import { ProfilePicker, profileModelHint } from "./ProfilePicker";
import { Button, ErrorText, Field, Select, Textarea } from "./ui";
import { runnersQuery } from "../runners";
import { NoRunnerNotice } from "./NoRunner";
import { NoHarness } from "./NoHarness";

export function NewSessionDialog({
  projectId,
  open,
  onClose,
  worktreeId,
  initialPrompt,
}: {
  projectId: string;
  open: boolean;
  onClose: () => void;
  worktreeId?: string;
  /** What the session is asked first, written for the person to change. */
  initialPrompt?: string;
}) {
  const worktrees = useQuery(worktreesQuery(projectId));
  const harnesses = useHarnesses(projectId);
  const start = useStartSession(projectId);
  const navigate = useNavigate();
  const [worktree, setWorktree] = useState(worktreeId ?? "");
  // The project's default until one is picked: it's the demo agent once we know it's the tutorial's project.
  const [picked, setHarness] = useState<HarnessId | null>(null);
  const harness = picked ?? harnesses.first;
  const none = harnesses.data?.length === 0;
  const [prompt, setPrompt] = useState(initialPrompt ?? "");
  const [model, setModel] = useState("");
  const [profile, setProfile] = useState<Profile | undefined>();
  const [mode, setMode] = useState("");
  // A chat unless the profile or this choice says terminal.
  const [terminalPicked, setTerminal] = useState<boolean | null>(null);
  const terminal = terminalPicked ?? !!profile?.terminal;
  const [agent, setAgent] = useState<{ name: string; spec?: AgentSpec }>({ name: "" });
  const files = useAttachments(projectId);
  // Which of one's machines it runs on, when there are several: the default one unless picked.
  const runners = useQuery(runnersQuery).data ?? [];
  const [runner, setRunner] = useState("");

  useEffect(() => {
    if (!worktree && worktrees.data?.[0]) setWorktree(worktreeId ?? worktrees.data[0].id);
  }, [worktree, worktreeId, worktrees.data]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    start.mutate(
      {
        worktree_id: worktree,
        harness,
        prompt: prompt || undefined,
        model: model || undefined,
        profile_id: profile?.id,
        attachments: files.ids,
        permission_mode: mode || undefined,
        agent: agent.name || undefined,
        runner: runner || undefined,
        terminal: terminalPicked ?? undefined,
      },
      {
        onSuccess: (session) => {
          setPrompt("");
          files.clear();
          onClose();
          void navigate({ to: "/p/$projectId/sessions/$sessionId", params: { projectId, sessionId: session.id } });
        },
      },
    );
  };

  return (
    <Dialog open={open} onClose={onClose} title="New session" wide>
      <form onSubmit={submit} className="flex flex-col gap-4" {...files.dropProps}>
        {/* First, where it's seen: in a scrolling dialog a note at the end was cut off. */}
        {none && <NoHarness />}
        <NoRunnerNotice />
        {worktrees.data?.length === 0 && (
          <p className="rounded-lg bg-waiting-soft px-3 py-2 text-[#f5d59a]">
            This project has no worktrees yet. Create one on the Git page, or start work from a task.
          </p>
        )}
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Worktree" htmlFor="ns-wt">
            <Select id="ns-wt" value={worktree} onChange={(e) => setWorktree(e.target.value)}>
              {worktrees.data?.map((wt) => (
                <option key={wt.id} value={wt.id}>
                  {worktreeLabel(wt)}
                  {wt.is_main ? " (main)" : ""}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Harness" htmlFor="ns-harness">
            <Select
              id="ns-harness"
              value={harness}
              disabled={!!agent.spec}
              title={agent.spec ? "The agent's harness" : undefined}
              onChange={(e) => {
                setHarness(harnessOf(e.target.value));
                setModel("");
                setMode("");
                setProfile(undefined);
              }}
            >
              {(harnesses.data ?? [{ harness: preferredHarness(), installed: true, version: null, path: null }]).map((h) => (
                <option key={h.harness} value={h.harness} disabled={!h.installed}>
                  {harnessName(h.harness)}
                  {h.installed ? "" : " (not installed)"}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        <Field label="Agent" htmlFor="ns-agent" hint={agentHint(agent.spec) ?? "An agent brings its own instructions and permissions."}>
          <AgentPicker
            id="ns-agent"
            projectId={projectId}
            value={agent.name}
            onChange={(name, spec) => {
              setAgent({ name, spec });

              if (spec) {
                setHarness(spec.harness);
                setModel("");
                setMode("");
                setProfile(undefined);
              }
            }}
          />
        </Field>
        <Field label="Prompt (optional)" htmlFor="ns-prompt" hint="Sent as the first message.">
          <Textarea
            id="ns-prompt"
            rows={5}
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onPaste={files.onPaste}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.form?.requestSubmit();
            }}
            placeholder="Investigate why the orders listing is slow and propose a fix."
            className={files.dragging ? "!border-accent" : undefined}
          />
        </Field>
        <div className="-mt-2 flex items-start gap-2">
          <AttachButton onFiles={files.add} disabled={files.full} className="-ml-1.5" labelled />
          <AttachmentList items={files.items} onRemove={files.remove} className="pt-0.5" />
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Profile" htmlFor="ns-profile">
            <ProfilePicker id="ns-profile" harness={harness} value={profile?.id ?? ""} onChange={(_, p) => setProfile(p)} />
          </Field>
          <Field label="Model" htmlFor="ns-model" hint={profileModelHint(profile, model) ?? "Star models to keep them at the top."}>
            <ModelPicker id="ns-model" harness={harness} value={model} onChange={setModel} />
          </Field>
          <RunsAsSelect
            id="ns-runs-as"
            harness={harness}
            terminal={terminal}
            onChange={(t) => {
              setTerminal(t);
              setMode("");
            }}
          />
          <Field label="Mode" htmlFor="ns-mode">
            <ModeSelect id="ns-mode" harness={harness} chat={startsAsChat(harness, terminal)} value={mode} onChange={setMode} />
          </Field>
          {runners.length > 1 && (
            <Field label="Machine" htmlFor="ns-runner" hint="Your runner it runs on, as you.">
              <Select id="ns-runner" value={runner} onChange={(e) => setRunner(e.target.value)}>
                {[...runners]
                  .sort((a, b) => Number(b.is_default) - Number(a.is_default))
                  .map((r) => (
                    <option key={r.id} value={r.is_default ? "" : r.id}>
                      {r.name}
                      {r.online ? "" : " (offline: it starts once it's back)"}
                    </option>
                  ))}
              </Select>
            </Field>
          )}
        </div>
        <DialogFooter>
        <ErrorText error={start.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={start.isPending || !worktree || files.blocked || none}>
            Start session
          </Button>
        </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}
