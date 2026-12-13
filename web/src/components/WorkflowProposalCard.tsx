import { useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useRouterState } from "@tanstack/react-router";
import { Check, MessageSquareReply, Workflow as WorkflowIcon, X } from "lucide-react";

import type { Workflow, WorkflowProposal } from "../api";
import { boardQuery, pluginViewsQuery, useDecideProposal, useReplyToProposal } from "../queries";
import { Markdown } from "./Markdown";
import { Button, ErrorText, Textarea } from "./ui";
import { defaultWorkflow } from "../workflows";

/** What a proposed workflow changes against the current one, in short lines. */
export function workflowChanges(from: Workflow, to: Workflow): string[] {
  const out: string[] = [];

  if (from.name !== to.name) out.push(`Renamed to “${to.name}”`);
  const before = new Map(from.states.map((s) => [s.id, s]));
  const after = new Map(to.states.map((s) => [s.id, s]));

  for (const s of to.states) {
    const old = before.get(s.id);

    if (!old) out.push(`New state ${s.name}`);
    else if (old.name !== s.name) out.push(`State ${old.name} renamed to ${s.name}`);
    else if ((old.stages ?? []).map((x) => x.name).join() !== (s.stages ?? []).map((x) => x.name).join()) {
      out.push(`Stages of ${s.name}: ${(s.stages ?? []).map((x) => x.name).join(" → ") || "none"}`);
    }
  }

  for (const s of from.states) if (!after.has(s.id)) out.push(`State ${s.name} removed (its tasks move to the first state)`);

  if (from.states.map((s) => s.id).join() !== to.states.filter((s) => before.has(s.id)).map((s) => s.id).join()
    && from.states.every((s) => after.has(s.id))) {
    out.push("States reordered");
  }

  if (from.initial !== to.initial) out.push(`New tasks start in ${after.get(to.initial)?.name ?? to.initial}`);

  if (from.free_moves !== to.free_moves) out.push(to.free_moves ? "Tasks can be moved anywhere by hand" : "Tasks move only with buttons");
  const nodes = new Map(from.nodes.map((n) => [n.id, JSON.stringify({ ...n, x: 0, y: 0 })]));
  const ids = new Set(to.nodes.map((n) => n.id));
  const added = to.nodes.filter((n) => !nodes.has(n.id)).length;
  const removed = from.nodes.filter((n) => !ids.has(n.id)).length;
  const changed = to.nodes.filter((n) => nodes.has(n.id) && nodes.get(n.id) !== JSON.stringify({ ...n, x: 0, y: 0 })).length;
  const edges = (w: Workflow) => new Set(w.edges.map((e) => `${e.from}>${e.to}>${e.on}`));
  const [eFrom, eTo] = [edges(from), edges(to)];
  const rewired = [...eTo].some((e) => !eFrom.has(e)) || [...eFrom].some((e) => !eTo.has(e));

  const parts = [
    added && `${added} added`,
    removed && `${removed} removed`,
    changed && `${changed} changed`,
  ].filter(Boolean);

  if (parts.length) out.push(`Steps: ${parts.join(", ")}`);
  else if (rewired) out.push("Steps connected differently");


  return out;
}

/** A workflow change the assistant or a plugin's agent proposed: why, what, and Apply / Discard / Reply. */
export function WorkflowProposalCard({
  projectId,
  proposal,
  canApply,
  collapsible = false,
  edited,
}: {
  projectId: string;
  proposal: WorkflowProposal;
  canApply: boolean;
  /** In the editor, as changed there: what Apply applies. */
  edited?: Workflow;
  /** Next to a conversation that already tells it: the summary and changes fold away. */
  collapsible?: boolean;
}) {
  const [details, setDetails] = useState(!collapsible);
  // There already: no link to it.
  const onWorkflowPage = useRouterState({ select: (s) => s.location.pathname.endsWith("/workflow") });
  const board = useQuery(boardQuery(projectId));
  // A plugin's agent proposed it: the plugin by its name, as the project's views name it.
  const views = useQuery({ ...pluginViewsQuery(projectId), enabled: !!proposal.plugin }).data;
  const byPlugin = proposal.plugin ? (views?.find((v) => v.plugin === proposal.plugin)?.plugin_name ?? proposal.plugin) : null;
  const decide = useDecideProposal(projectId);
  const reply = useReplyToProposal(projectId);
  const [replying, setReplying] = useState(false);
  const [text, setText] = useState("");
  const qc = useQueryClient();
  const navigate = useNavigate();
  // Compared with the workflow it was made for.
  const target = board.data && (board.data.workflows.find((w) => w.id === proposal.workflow_id) ?? defaultWorkflow(board.data));
  // A new workflow has nothing to compare with: its states say what it is.
  const added = !!proposal.new;
  const changes = added ? [] : target ? workflowChanges(target.workflow, proposal.workflow) : [];

  const send = (e: FormEvent) => {
    e.preventDefault();

    if (!text.trim()) return;
    // Closed at once: the answer comes back as a new proposal or in the conversation.
    setReplying(false);
    reply.mutate(text, { onSuccess: () => setText(""), onError: () => setReplying(true) });
  };

  return (
    <section
      aria-label="Proposed workflow change"
      className="flex flex-col gap-2 rounded-xl border border-accent bg-[#2a1d12] px-3.5 py-3"
    >
      <div className="flex items-center gap-2">
        <WorkflowIcon size={15} className="text-accent" aria-hidden="true" />
        <b className="flex-1">
          {added
            ? `Proposed new workflow: ${proposal.workflow.name}`
            : (board.data?.workflows.length ?? 0) > 1 && target
              ? `Proposed change to ${target.workflow.name}`
              : "Proposed workflow change"}
        </b>
        {!added && !onWorkflowPage && (
          <Link
            to="/p/$projectId/workflow"
            params={{ projectId }}
            search={{ workflow: target?.id, proposal: true }}
            className="shrink-0 text-[12.5px] text-[#ffb98a] hover:underline"
            title={target ? `Open the proposal on ${target.workflow.name}'s canvas, to change it before applying it` : undefined}
          >
            Open in editor
          </Link>
        )}
      </div>
      {byPlugin && <p className="text-[12.5px] text-[#cfa98a]">By an agent of {byPlugin}, for you to apply</p>}
      {added && (
        <p className="text-[12.5px] text-[#cfa98a]" aria-label="Its states">
          {proposal.workflow.states.map((s) => s.name).join(" → ")} · a new workflow beside the others
        </p>
      )}
      {collapsible && (
        <button
          type="button"
          aria-expanded={details}
          onClick={() => setDetails((v) => !v)}
          className="self-start text-[12.5px] text-[#ffb98a] hover:underline"
        >
          {details ? "Hide the details" : "Show the details"}
        </button>
      )}
      {details && (
        <>
      {proposal.summary && (
        <div className="max-h-32 overflow-y-auto text-[13px] text-fg-2">
          <Markdown>{proposal.summary}</Markdown>
        </div>
      )}
      {proposal.changes.length > 0 && (
        <ol className="flex flex-col gap-1.5" aria-label="Changes">
          {proposal.changes.map((c, i) => (
            <li key={i} className="rounded-lg bg-[#1d150d] px-3 py-2 text-[13px]">
              <p className="font-medium text-fg">{c.what}</p>
              <p className="text-[12.5px] text-[#cfa98a]">{c.why}</p>
              {c.tasks.length > 0 && (
                <p className="mt-1 flex flex-wrap gap-1.5 text-[12px]">
                  {c.tasks.map((n) => {
                    const t = board.data?.tasks.find((x) => x.number === n);

                    return t ? (
                      <Link
                        key={n}
                        to="/p/$projectId/tasks/$taskId"
                        params={{ projectId, taskId: t.id }}
                        className="rounded border border-[#5a3c22] px-1.5 text-[#ffb98a] hover:underline"
                        title={t.title}
                      >
                        #{n}
                      </Link>
                    ) : (
                      <span key={n} className="rounded border border-[#5a3c22] px-1.5 text-subtle">
                        #{n}
                      </span>
                    );
                  })}
                </p>
              )}
            </li>
          ))}
        </ol>
      )}
      {changes.length > 0 && (
        <details className="text-[12.5px] text-[#cfa98a]">
          <summary className="cursor-pointer text-subtle hover:text-fg-2">What changes in the workflow</summary>
          <ul className="mt-1 list-disc pl-5">
            {changes.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        </details>
      )}
      {board.data && !added && changes.length === 0 && <p className="text-[12.5px] text-subtle">No difference to the current workflow.</p>}
        </>
      )}
      <ErrorText error={decide.error ?? reply.error} />
      {replying && (
        <form onSubmit={send} className="flex flex-col gap-2">
          <Textarea
            rows={3}
            value={text}
            onChange={(e) => setText(e.target.value)}
            aria-label="Your answer to the proposal"
            placeholder={added ? "Call it Triage, and add a column for…" : "Keep the review limit, but add a stage for…"}
            autoFocus
          />
          <div className="flex justify-end gap-2">
            <Button onClick={() => setReplying(false)}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={!text.trim() || reply.isPending}>
              Send
            </Button>
          </div>
        </form>
      )}
      {canApply ? (
        !replying && (
          <div className="flex flex-wrap justify-end gap-2">
            {proposal.session_id && (
              <Button onClick={() => setReplying(true)}>
                <MessageSquareReply size={14} aria-hidden="true" /> Reply
              </Button>
            )}
            <Button onClick={() => decide.mutate({ apply: false })} disabled={decide.isPending}>
              <X size={14} aria-hidden="true" /> Discard
            </Button>
            <Button
              variant="primary"
              onClick={() => {
                const before = new Set(board.data?.workflows.map((w) => w.id));

                decide.mutate(
                  { apply: true, workflow: edited },
                  {
                    // A new workflow opens in the editor, to look at it and change it.
                    onSuccess: async () => {
                      if (!added) return;
                      const fresh = await qc.fetchQuery(boardQuery(projectId));
                      const made = fresh.workflows.find((w) => !before.has(w.id));

                      if (made) void navigate({ to: "/p/$projectId/workflow", params: { projectId }, search: { workflow: made.id } });
                    },
                  },
                );
              }}
              disabled={decide.isPending}
            >
              <Check size={14} aria-hidden="true" /> {added ? "Add workflow" : "Apply"}
            </Button>
          </div>
        )
      ) : (
        <p className="text-[12.5px] text-subtle">A project owner applies or discards it.</p>
      )}
    </section>
  );
}
