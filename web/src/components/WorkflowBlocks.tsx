import { useEffect, useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, Bot, ChevronDown, ChevronRight } from "lucide-react";

import { api, type BlockIssue, type BlockResult, type Composition, type HarnessId, type ProjectWorkflow, type Workflow, type WorkflowBlock } from "../api";
import type { LibraryUse } from "../gen/LibraryUse";
import { harnessName, harnessOf, preferredHarness } from "../harness";
import { blocksQuery, composeQuery, harnessesQuery, useAddBlock, useAddWorkflow, useStartAssistant } from "../queries";
import { ColumnNames, newColumns } from "./ColumnNames";
import { Dialog } from "./Dialog";
import { useLibraryChoices } from "./Library";
import { blocksOf } from "./WorkflowInspector";
import { Button, ErrorText, Input, Select } from "./ui";

/** The columns of a workflow as chips, for a preview. */
function Columns({ wf }: { wf: Workflow }) {
  return (
    <ol aria-label="Columns" className="flex flex-wrap items-center gap-1">
      {wf.states.map((s, i) => (
        <li key={s.id} className="flex items-center gap-1">
          {i > 0 && <ChevronRight size={12} className="text-subtle" aria-hidden="true" />}
          <span className="rounded-full border border-line-strong bg-surface px-2 py-0.5 text-[12px] text-fg-2">
            {s.name}
            {!!s.stages?.length && <span className="text-subtle"> · {s.stages.map((st) => st.name).join(", ")}</span>}
          </span>
        </li>
      ))}
    </ol>
  );
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-[12.5px] font-medium text-fg-2">{label}</span>
      {children}
    </label>
  );
}

const BLOCKS = [
  ["plan", "Plan", "An agent plans the task; you approve the plan before anything is built."],
  ["yours", "Your review", "You look at what the agent built, and accept it or ask for changes."],
  ["ai", "AI review", "A reviewer agent sends the work back until it approves; then you review."],
  ["pr", "Pull request", "Accepted work is committed, pushed and opened as a pull request; done on merge."],
] as const;

type BlockKey = (typeof BLOCKS)[number][0];

/** Adds a workflow to the project: built from the ticked blocks, or a copy of the shown one. */
export function NewWorkflowDialog({
  projectId,
  open,
  onClose,
  current,
  workflows,
  onAdded,
}: {
  projectId: string;
  open: boolean;
  onClose: () => void;
  current: ProjectWorkflow;
  workflows: ProjectWorkflow[];
  onAdded: (id: string) => void;
}) {
  const add = useAddWorkflow(projectId);
  const [name, setName] = useState("");
  // "blocks", "copy:<workflow id>" (any of the project's), or the id of a workflow in the library.
  const [from, setFrom] = useState("blocks");
  const [ticked, setTicked] = useState<Record<BlockKey, boolean>>({ plan: false, yours: true, ai: false, pr: false });
  const [harness, setHarness] = useState<HarnessId>(preferredHarness);
  useEffect(() => {
    if (!open) return;
    setName("");
    setFrom("blocks");
    add.reset();
    // Reset when opened.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  // An AI review ends with yours, and a pull request opens after it.
  const implied = ticked.ai || ticked.pr;
  const agents = ticked.plan || ticked.yours || implied;

  const composition: Composition = {
    plan: ticked.plan ? "plan" : "none",
    review: ticked.ai ? "ai" : ticked.yours || ticked.pr ? "yours" : "none",
    finish: ticked.pr ? "pull_request" : "done",
    harness,
  };

  const harnesses = useQuery(harnessesQuery);
  const preview = useQuery({ ...composeQuery(projectId, composition), enabled: open && from === "blocks" });
  const templates = useLibraryChoices("workflow", open);
  const template = templates.find((t) => t.id === from);

  // Using one from the library only reads it: nothing is saved until "Add workflow".
  const fromTemplate = useQuery({
    queryKey: ["templates", "use", from, projectId],
    queryFn: () => api<BlockResult>(`${template?.base}/${from}/use`, { method: "POST", body: { project: projectId } satisfies LibraryUse }),
    enabled: open && !!template,
  });

  const installed = (harnesses.data ?? []).filter((h) => h.installed && !h.descriptor.tutorial_only);
  const copied = from.startsWith("copy:") ? workflows.find((w) => `copy:${w.id}` === from) : undefined;
  const base = copied ? copied.workflow : template ? fromTemplate.data?.workflow : preview.data;
  const named = name.trim() || (copied ? "" : (base?.name ?? ""));
  const taken = !!named && workflows.some((w) => w.workflow.name.trim().toLowerCase() === named.toLowerCase());

  const submit = (e: React.FormEvent) => {
    e.preventDefault();

    if (!base || !named || taken) return;
    add.mutate(
      { ...structuredClone(base), name: named },
      {
        onSuccess: (w) => {
          onClose();
          onAdded(w.id);
        },
      },
    );
  };

  return (
    <Dialog open={open} onClose={onClose} title="New workflow" wide>
      <form onSubmit={submit} className="flex flex-col gap-4">
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Name">
            <Input
              aria-label="Name"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={copied ? "Bugs" : (template?.name ?? base?.name ?? "")}
              autoFocus
            />
          </Field>
          <Field label="Start from">
            <Select aria-label="Start from" value={from} onChange={(e) => setFrom(e.target.value)}>
              <option value="blocks">Blocks</option>
              {/* The one open first: what one would copy most often. */}
              {[current, ...workflows.filter((w) => w.id !== current.id)].map((w) => (
                <option key={w.id} value={`copy:${w.id}`}>
                  {`A copy of ${w.workflow.name}`}
                </option>
              ))}
              {templates.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.shared ? `“${t.name}”, shared` : `“${t.name}” from your library`}
                </option>
              ))}
            </Select>
          </Field>
        </div>
        {taken && <span className="text-[12px] text-waiting">The project already has a workflow by this name.</span>}
        {template && (
          <div className="flex min-h-16 flex-col gap-2 rounded-lg border border-line bg-surface/40 p-3">
            <ErrorText error={fromTemplate.error} />
            {template.description && <p className="text-[12.5px] text-muted">{template.description}</p>}
            {fromTemplate.data && <Columns wf={fromTemplate.data.workflow} />}
          </div>
        )}
        {copied && (
          <div className="flex flex-col gap-2 rounded-lg border border-line bg-surface/40 p-3">
            <Columns wf={copied.workflow} />
          </div>
        )}
        {from === "blocks" && (
          <>
            <fieldset className="grid gap-2 sm:grid-cols-2">
              <legend className="mb-1.5 text-[12.5px] font-medium text-fg-2">Blocks to include</legend>
              {BLOCKS.map(([key, label, text]) => {
                const forced = key === "yours" && implied;

                return (
                  <label
                    key={key}
                    className="flex items-start gap-2.5 rounded-lg border border-line-strong bg-surface p-3 has-[:checked]:border-accent"
                  >
                    <input
                      type="checkbox"
                      aria-label={label}
                      checked={ticked[key] || forced}
                      disabled={forced}
                      onChange={(e) => setTicked({ ...ticked, [key]: e.target.checked })}
                      className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]"
                    />
                    <span className="flex flex-col gap-0.5">
                      <span className="text-[13px] font-semibold text-fg">{label}</span>
                      <span className="text-[12px] leading-snug text-muted">{text}</span>
                      {forced && (
                        <span className="text-[12px] leading-snug text-subtle">
                          Always with {ticked.ai ? "an AI review: it ends with yours" : "a pull request: you accept the work before it is pushed"}.
                        </span>
                      )}
                    </span>
                  </label>
                );
              })}
            </fieldset>
            {agents ? (
              <Field label="Agents run in">
                <Select aria-label="Agents run in" value={harness} onChange={(e) => setHarness(harnessOf(e.target.value))}>
                  {(installed.length ? installed.map((h) => h.harness) : [preferredHarness()]).map((h) => (
                    <option key={h} value={h}>
                      {harnessName(h)}
                    </option>
                  ))}
                </Select>
              </Field>
            ) : (
              <p className="text-[12.5px] text-muted">With no block it is a plain kanban board: you move the tasks, nothing runs by itself.</p>
            )}
            <div className="flex min-h-16 flex-col gap-2 rounded-lg border border-line bg-surface/40 p-3">
              <ErrorText error={preview.error} />
              {preview.data && (
                <>
                  <p className="text-[13px] font-semibold text-fg" data-testid="composed-name">
                    {preview.data.name}
                  </p>
                  <Columns wf={preview.data} />
                </>
              )}
            </div>
          </>
        )}
        <p className="text-[12.5px] text-muted">
          It gets its own board, and you can change it in the editor. New tasks still go to the default workflow
          {` (${workflows.find((w) => w.is_default)?.workflow.name ?? current.workflow.name})`}: pick this one when you create a task, send
          imported items to it with rules in the project settings, or make it the default from its tab&apos;s “…” menu.
        </p>
        <ErrorText error={add.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!base || !named || taken || add.isPending}>
            Add workflow
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

/** A sensible column for a block to go after (or into). */
function defaultColumn(wf: Workflow, block: WorkflowBlock): string {
  if (block === "plan") return wf.initial;
  const ids = wf.states.map((s) => s.id);
  const reviews = ids.filter((id) => /review/i.test(id) && !/plan/i.test(id));

  return reviews.at(-1) ?? ids.at(-2) ?? ids[0] ?? "";
}

/** Adds a block to the draft; what it couldn't wire comes back as issues. */
export function AddBlockDialog({
  open,
  onClose,
  draft,
  onAdded,
}: {
  open: boolean;
  onClose: () => void;
  draft: Workflow;
  /** `name`: the block's, for the things to check. */
  onAdded: (wf: Workflow, issues: BlockIssue[], name: string) => void;
}) {
  const blocks = useQuery(blocksQuery);
  const choices = (blocks.data ?? []).filter((b) => !b.new_only);
  // A task opens one pull request: a workflow has at most one such block.
  const hasPr = draft.nodes.some((n) => n.type === "pull_request");
  const taken = (b: WorkflowBlock) => b === "pull_request" && hasPr;
  // Where a block is already: adding it again is allowed (a second review column), but should be meant.
  const present = blocksOf(draft);

  const already = (name: string) => {
    const states = present.filter((p) => p.name === name).flatMap((p) => p.states);

    return states.length ? draft.states.filter((s) => states.includes(s.id)).map((s) => s.name) : null;
  };

  // Blocks from the library (one's own and those shared), next to the built-in ones.
  const own = useLibraryChoices("block", open);
  // A built-in block, or the id of one's own.
  const [block, setBlock] = useState<WorkflowBlock | string>(hasPr ? "review" : "pull_request");
  const [column, setColumn] = useState("");
  const [backTo, setBackTo] = useState("");
  // Added, with a column name the workflow has already: name them first.
  const [naming, setNaming] = useState<BlockResult | null>(null);
  const addBuiltIn = useAddBlock();

  const addOwn = useMutation({
    mutationFn: (body: LibraryUse) => api<BlockResult>(`${own.find((e) => e.id === block)?.base}/${block}/use`, { method: "POST", body }),
  });

  const mine = own.find((e) => e.id === block);
  const add = mine ? addOwn : addBuiltIn;
  const info = choices.find((b) => b.block === block);
  const name = mine?.name ?? info?.name;
  const into = info?.placement === "into";

  useEffect(() => {
    if (open) {
      if (hasPr && block === "pull_request") setBlock("review");
      setColumn(info ? defaultColumn(draft, info.block) : (draft.states.at(-2) ?? draft.states[0])?.id ?? "");
      setNaming(null);
      addBuiltIn.reset();
      addOwn.reset();
    }
    // Only a new block or opening picks a fresh column.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, block]);

  return (
    <Dialog open={open} onClose={onClose} title="Add a block" wide>
      {naming && name ? (
        <ColumnNames
          before={draft}
          after={naming.workflow}
          onBack={() => setNaming(null)}
          onDone={(wf) => {
            // What to check was written with the block's own names: in the names given now.
            const renamed = naming.workflow.states.flatMap((s) => {
              const now = wf.states.find((x) => x.id === s.id)?.name;

              return now && now !== s.name ? [[s.name, now] as const] : [];
            });

            const issues = naming.issues.map((i) => ({ ...i, text: renamed.reduce((t, [old, now]) => t.replaceAll(old, now), i.text) }));
            onAdded(wf, issues, name);
            onClose();
          }}
        />
      ) : (
      <div className="flex flex-col gap-4">
        <div role="radiogroup" aria-label="Block" className="grid gap-2 sm:grid-cols-2">
          {choices.map((b) => (
            <button
              key={b.block}
              type="button"
              role="radio"
              aria-checked={b.block === block}
              disabled={taken(b.block)}
              onClick={() => setBlock(b.block)}
              className="flex flex-col gap-1 rounded-lg border border-line-strong bg-surface p-3 text-left hover:bg-surface-2 disabled:opacity-50 disabled:hover:bg-surface aria-checked:border-accent aria-checked:ring-2 aria-checked:ring-accent/30"
            >
              <span className="flex items-center gap-2 text-[13px] font-semibold text-fg">
                {b.name}
                {!taken(b.block) && already(b.name) && (
                  <span className="rounded-full bg-surface-2 px-1.5 text-[11px] font-normal text-muted">Already in {already(b.name)!.join(" and ")}</span>
                )}
              </span>
              <span className="text-[12px] leading-snug text-muted">{taken(b.block) ? "This workflow has its pull request already." : b.description}</span>
            </button>
          ))}
          {own.map((e) => (
            <button
              key={e.id}
              type="button"
              role="radio"
              aria-checked={e.id === block}
              onClick={() => setBlock(e.id)}
              className="flex flex-col gap-1 rounded-lg border border-line-strong bg-surface p-3 text-left hover:bg-surface-2 aria-checked:border-accent aria-checked:ring-2 aria-checked:ring-accent/30"
            >
              <span className="text-[13px] font-semibold text-fg">
                {e.name} <span className="font-normal text-subtle">· {e.shared ? "shared" : "your library"}</span>
              </span>
              <span className="text-[12px] leading-snug text-muted">{e.description || e.columns.join(" → ")}</span>
            </button>
          ))}
        </div>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={into ? "Into column" : "After column"}>
            <Select aria-label={into ? "Into column" : "After column"} value={column} onChange={(e) => setColumn(e.target.value)}>
              {draft.states.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name}
                </option>
              ))}
            </Select>
          </Field>
          {block !== "plan" && (
            <Field label="Request changes goes back to">
              <Select aria-label="Request changes goes back to" value={backTo} onChange={(e) => setBackTo(e.target.value)}>
                <option value="">Automatic: where the work is built</option>
                {draft.states.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
              </Select>
            </Field>
          )}
        </div>
        <ErrorText error={add.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={!name || !column || add.isPending}
            onClick={() => {
              const added = {
                onSuccess: (r: BlockResult) => {
                  if (newColumns(draft, r.workflow).some((c) => c.clash)) {
                    setNaming(r);

                    return;
                  }

                  onAdded(r.workflow, r.issues, name ?? "block");
                  onClose();
                },
              };

              if (mine) {
                addOwn.mutate({ workflow: draft, after: column, back_to: backTo || undefined }, added);

                return;
              }

              if (!info) return;
              addBuiltIn.mutate(
                {
                  workflow: draft,
                  block: info.block,
                  at: into ? { into: column } : { after: column },
                  back_to: info.block !== "plan" && backTo ? backTo : undefined,
                },
                added,
              );
            }}
          >
            Add {name ?? "block"}
          </Button>
        </div>
      </div>
      )}
    </Dialog>
  );
}

/** What a block couldn't wire, while the draft still has it as it was. */
export function openIssues(issues: BlockIssue[], base: Workflow, draft: Workflow): BlockIssue[] {
  const same = <T,>(a: T, b: T) => JSON.stringify(a) === JSON.stringify(b);

  const stateOf = (wf: Workflow, id: string) => ({
    state: wf.states.find((s) => s.id === id),
    nodes: wf.nodes.filter((n) => n.state === id),
    edges: wf.edges.filter((e) => wf.nodes.some((n) => n.state === id && n.id === e.from)),
  });

  return issues.filter((i) =>
    i.node
      ? same(
          base.nodes.find((n) => n.id === i.node),
          draft.nodes.find((n) => n.id === i.node),
        )
      : same(stateOf(base, i.state), stateOf(draft, i.state)),
  );
}

/** The message that asks the assistant to finish wiring a block. */
function fixMessage(block: string, issues: BlockIssue[], draft: Workflow): string {
  const name = (id: string) => draft.states.find((s) => s.id === id)?.name ?? id;
  const lines = issues.map((i) => `- ${name(i.state)}${i.node ? ` (node ${i.node})` : ""}: ${i.text}`);

  return [
    `I added the block “${block}” to the workflow in the editor; it isn't saved yet. These parts couldn't be wired:`,
    "",
    ...lines,
    "",
    "Please fix them and propose the whole workflow with propose_workflow, keeping everything else as it is. The workflow in the editor:",
    "",
    "```json",
    JSON.stringify(draft),
    "```",
  ].join("\n");
}

/** The parts to check after adding a block: each selects its node or column. */
export function BlockIssues({
  projectId,
  block,
  action = "adding",
  issues,
  draft,
  onSelect,
  onDismiss,
  onAskAssistant,
}: {
  projectId: string;
  block: string;
  action?: "adding" | "updating";
  issues: BlockIssue[];
  draft: Workflow;
  onSelect: (i: BlockIssue) => void;
  onDismiss: () => void;
  /** The assistant was asked: its proposal replaces the draft. */
  onAskAssistant: () => void;
}) {
  const [open, setOpen] = useState(true);
  const start = useStartAssistant(projectId);
  const name = (id: string) => draft.states.find((s) => s.id === id)?.name ?? id;

  if (!issues.length && !start.isSuccess) return null;

  return (
    <section aria-label="Things to check" className="border-b border-line bg-waiting-soft/40 px-4 py-2 sm:px-5">
      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
          className="flex items-center gap-1.5 text-[13px] font-medium text-waiting"
        >
          <AlertTriangle size={14} aria-hidden="true" />
          {issues.length === 1 ? "1 thing to check" : `${issues.length} things to check`} after {action} {block}
          <ChevronDown size={14} className={open ? "rotate-180" : undefined} aria-hidden="true" />
        </button>
        <div className="ml-auto flex items-center gap-2">
          {start.isSuccess ? (
            <span className="text-[12.5px] text-muted">
              The assistant is on it; its proposal shows here.{" "}
              <Link to="/p/$projectId/assistant" params={{ projectId }} className="text-accent hover:underline">
                Open the chat
              </Link>
            </span>
          ) : (
            <Button
              disabled={start.isPending || !issues.length}
              onClick={() =>
                start.mutate({ text: fixMessage(block, issues, draft), attachments: [] }, { onSuccess: onAskAssistant })
              }
              className="!min-h-8 max-sm:!min-h-10"
            >
              <Bot size={14} aria-hidden="true" /> Fix with the assistant
            </Button>
          )}
          <Button variant="ghost" onClick={onDismiss} className="!min-h-8 max-sm:!min-h-10">
            Dismiss all
          </Button>
        </div>
      </div>
      <ErrorText error={start.error} />
      {open && issues.length > 0 && (
        <ul className="mt-1.5 flex max-h-36 flex-col gap-1 overflow-auto">
          {issues.map((i, k) => (
            <li key={k}>
              <button
                type="button"
                onClick={() => onSelect(i)}
                className="flex w-full items-start gap-2 rounded-md px-1.5 py-1 text-left text-[12.5px] text-fg-2 hover:bg-surface-2"
              >
                <span className="shrink-0 font-medium text-fg">{name(i.state)}</span>
                <span>{i.text}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
