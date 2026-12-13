import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import {
  BookOpen,
  Bot,
  Check,
  CircleCheck,
  FileCode2,
  Flag,
  FileText,
  Globe,
  MessageSquareQuote,
  Pencil,
  Plug,
  Plus,
  RefreshCw,
  Lock,
  Ticket,
  Trash2,
  TriangleAlert,
  User,
  X,
  type LucideIcon,
} from "lucide-react";

import { boardQuery } from "../../queries";
import type { DiffLine, Dispute, Knowledge, KnowledgeInput, KnowledgeSettings, KnowledgeSource, Label, Settle, SourceKind } from "./types";
import {
  sourceChangeQuery,
  knowledgeQuery,
  useAddKnowledge,
  useCheckKnowledge,
  useConfirmKnowledge,
  useDeleteKnowledge,
  useDisputeKnowledge,
  useEditKnowledge,
  useReviewKnowledge,
  useSettleDispute,
} from "./queries";
import { ask } from "../../components/Confirm";
import { modelName } from "../../models";
import { Dialog, DialogFooter } from "../../components/Dialog";
import { LabelEditor } from "../../components/Labels";
import { labels } from "../../sensitivity";
import { EntryText } from "./Text";
import { Button, ErrorText, Field, Input, Select, Textarea, ago } from "../../components/ui";
import { frame } from "../frame";
import { useExtras, type EntryExtras } from "./extras";

// An entry of a project's knowledge: a short fact with where it came from,
// and what a person does with it (accept or reject an agent's, change, delete).

const sourceKinds: { kind: SourceKind; label: string; icon: LucideIcon; hint: string }[] = [
  { kind: "code", label: "Code", icon: FileCode2, hint: "path:lines, e.g. src/auth.rs:40-58" },
  { kind: "url", label: "Page", icon: Globe, hint: "The page's title" },
  { kind: "issue", label: "Issue", icon: Ticket, hint: "Its key, e.g. PROJ-12" },
  { kind: "file", label: "File", icon: FileText, hint: "The file's name" },
  { kind: "answer", label: "Answer", icon: MessageSquareQuote, hint: "Who said it, where" },
  { kind: "mcp", label: "MCP tool", icon: Plug, hint: "The server and tool" },
  { kind: "person", label: "Person", icon: User, hint: "Who knows it" },
];

/** Whether Stithy can tell when the source changes (as the server decides). */
const checkable = (s: KnowledgeSource) => s.kind === "code" || s.kind === "url" || s.kind === "issue" || (s.kind === "mcp" && !!s.url);

/** A source changed or is gone since the entry was written. */
export const isStale = (k: Knowledge) => k.sources.some((s) => s.check === "changed" || s.check === "gone");

/** What an agent is asked to recheck an entry. */
const recheckPrompt = (k: Knowledge) =>
  `Check whether K${k.number} of the project's knowledge (“${k.title}”) still holds: a source changed since it was written. Read it with knowledge_get, which shows what changed, then look at its sources as they are now. If it still holds, say so. If it doesn't, propose the corrected entry with knowledge_propose, with replaces: ${k.number} and its sources.`;

/** A shared copy's source: the entry it follows. Made by sharing, never picked in the editor. */
const entryKind = { kind: "entry" as const, label: "Entry", icon: BookOpen, hint: "K2 of a project" };

const kindOf = (kind: SourceKind) => (kind === "entry" ? entryKind : (sourceKinds.find((k) => k.kind === kind) ?? sourceKinds[0]!));

/** "user:ana" → "ana", "agent:#3" → "agent #3". */
export const authorName = (author: string) => author.replace(/^user:/, "").replace(/^agent:#/, "agent #");

const labelOf = (label: Label) => labels.find((l) => l.label === label) ?? labels[1]!;

const stateBadge: Record<Knowledge["state"], { label: string; className: string } | null> = {
  proposed: { label: "To review", className: "bg-accent-soft text-[#ffb98a]" },
  accepted: null,
  rejected: { label: "Rejected", className: "bg-surface-2 text-muted" },
  superseded: { label: "Replaced", className: "bg-surface-2 text-muted" },
};

export function KnowledgeCard({
  projectId,
  entry: k,
  settings,
  onTag,
  onTopic,
  canReview = true,
  highlighted = false,
  onNotice,
}: {
  projectId: string;
  entry: Knowledge;
  settings: KnowledgeSettings;
  /** The one a link asked for. */
  highlighted?: boolean;
  /** Says what a change did, outside the card (it may leave the list). */
  onNotice?: (text: string) => void;
  /** The person may accept and reject proposals (else only the project's reviewers do). */
  canReview?: boolean;
  /** Filter the list by a tag. */
  onTag?: (tag: string) => void;
  /** Filter the list by a topic. */
  onTopic?: (topic: string) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [disputing, setDisputing] = useState(false);
  const inUse = k.state === "accepted" || k.state === "proposed";
  const open = k.disputes.filter((d) => !d.resolved);
  const review = useReviewKnowledge(projectId);
  const remove = useDeleteKnowledge(projectId);
  const check = useCheckKnowledge(projectId);
  const confirm = useConfirmKnowledge(projectId);
  const stale = isStale(k) && (k.state === "accepted" || k.state === "proposed");
  const board = useQuery(boardQuery(projectId));
  // What other plugins add to the entry (who sees it, where it is shared).
  const more: EntryExtras = useExtras(projectId, k);
  const blocked = more.blocked ?? null;
  const task = board.data?.tasks.find((t) => t.id === k.task_id);
  const badge = stateBadge[k.state];
  const proposed = k.state === "proposed";

  const del = async () => {
    if (await ask({ title: `Delete K${k.number}?`, text: k.title, confirm: "Delete", danger: true })) remove.mutate(k.id);
  };

  return (
    <li
      id={`k${k.number}`}
      aria-label={`K${k.number} ${k.title}`}
      aria-current={highlighted || undefined}
      className={clsx("flex scroll-mt-20 flex-col gap-2 rounded-xl border bg-surface p-3.5", highlighted ? "border-accent ring-2 ring-accent/40" : proposed ? "border-accent/40" : "border-line", (k.state === "rejected" || k.state === "superseded") && "opacity-70")}>
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
        <span className="font-mono text-[12px] text-subtle">K{k.number}</span>
        <h3 className="min-w-0 flex-1 font-medium text-fg [overflow-wrap:anywhere]">{k.title}</h3>
        {stale && (
          <span className="flex items-center gap-1 rounded bg-waiting-soft px-1.5 py-0.5 text-[11px] text-[#f5d59a]" title="A source changed or is gone since it was written">
            <TriangleAlert size={11} aria-hidden="true" /> Out of date
          </span>
        )}
        {open.length > 0 && inUse && (
          <span className="flex items-center gap-1 rounded bg-waiting-soft px-1.5 py-0.5 text-[11px] text-[#f5d59a]" title="Someone says it, or an entry it contradicts, is wrong">
            <Flag size={11} aria-hidden="true" /> Disputed
          </span>
        )}
        {k.label !== "internal" && (
          <span className="flex items-center gap-1 rounded border border-line px-1.5 py-0.5 text-[11px] text-muted" title={labelOf(k.label).hint}>
            {k.label !== "public" && <Lock size={10} aria-hidden="true" />} {labelOf(k.label).name}
          </span>
        )}
        {more.note}
        {badge && (
          <span className={clsx("rounded px-1.5 py-0.5 text-[11px]", badge.className)}>
            {k.state === "superseded" && !k.superseded_by ? "No longer true" : badge.label}
            {k.ended_at && ` since ${ago(k.ended_at)}`}
          </span>
        )}
      </div>
      <EntryText className="text-[13.5px] text-fg-2" projectId={more.linksTo ?? undefined}>
        {k.body}
      </EntryText>
      <div className="flex flex-wrap items-center gap-1.5 text-[12px]">
        <span className="rounded border border-line px-1.5 py-0.5 text-fg-2">{k.category}</span>
        {k.topic &&
          (onTopic ? (
            <button type="button" onClick={() => onTopic(k.topic!)} title={`Only the topic ${k.topic}`} className="rounded bg-surface-2 px-1.5 py-0.5 text-fg-2 hover:text-fg">
              {k.topic}
            </button>
          ) : (
            <span className="rounded bg-surface-2 px-1.5 py-0.5 text-fg-2">{k.topic}</span>
          ))}
        {k.tags.map((t) =>
          onTag ? (
            <button key={t} type="button" onClick={() => onTag(t)} title={`Only #${t}`} className="rounded bg-surface-2 px-1.5 py-0.5 text-muted hover:text-fg">
              #{t}
            </button>
          ) : (
            <span key={t} className="rounded bg-surface-2 px-1.5 py-0.5 text-muted">
              #{t}
            </span>
          ),
        )}
      </div>
      <ul aria-label="Sources" className="flex flex-col gap-1">
        {k.sources.map((s, i) => (
          <SourceLine key={i} projectId={projectId} entry={k} position={i} source={s} />
        ))}
      </ul>
      <p className="text-[11.5px] text-subtle">
        {authorName(k.author)}
        {/* Named as everywhere else ("Haiku 5.5"), not the raw id or alias. */}
        {k.model && ` (${modelName(k.model)})`} · {ago(k.created_at)}
        {task && (
          <>
            {" · on "}
            <button type="button" onClick={() => void frame().open(task.id)} className="text-accent hover:underline">
              #{task.number}
            </button>
          </>
        )}
        {k.replaces && " · corrects an earlier entry"}
        {k.reviewed_by && !proposed && k.reviewed_by !== k.author && ` · ${k.state === "rejected" ? "rejected" : "accepted"} by ${authorName(k.reviewed_by)}`}
        {k.uses > 0 && ` · read ${k.uses}×`}
      </p>
      {inUse && open.map((d) => <DisputeLine key={d.id} projectId={projectId} entry={k} dispute={d} onSettled={onNotice} />)}
      <ErrorText error={review.error ?? remove.error ?? check.error ?? confirm.error} />
      {/* Said, not only on hover: a phone has none. */}
      {blocked && <p className="text-[12px] text-subtle">{blocked}</p>}
      {check.isSuccess && stale && (
        <p role="status" className="text-[12px] text-subtle">
          Checked just now: a source changed or is gone since it was written (below).
        </p>
      )}
      {check.isSuccess && !stale && (
        <p role="status" className="text-[12px] text-subtle">
          Checked just now: {k.sources.some((s) => s.check === "unchecked") ? "the sources that can be checked are" : "every source is"} as when it was written.
        </p>
      )}
      {stale && (
        <div className="flex flex-wrap items-center justify-end gap-2 rounded-lg bg-waiting-soft/50 px-2.5 py-2">
          <p className="min-w-0 flex-1 basis-48 text-[12.5px] text-fg-2">Does it still hold? Agents are told it may be out of date until you say.</p>
          <Button variant="ghost" onClick={() => void frame().startAgent(recheckPrompt(k))} title="Start an agent that checks it and proposes a correction">
            <Bot size={14} aria-hidden="true" /> Recheck with an agent
          </Button>
          <Button disabled={confirm.isPending} onClick={() => confirm.mutate(k.id)} title="Take its sources as they are now">
            <Check size={14} aria-hidden="true" /> Still true
          </Button>
        </div>
      )}
      <div className="flex flex-wrap justify-end gap-2">
        {k.sources.some(checkable) && (k.state === "accepted" || k.state === "proposed") && (
          <Button variant="ghost" className="sm:mr-auto" aria-label={`Check K${k.number}'s sources now`} title="Check the sources now" disabled={check.isPending} onClick={() => check.mutate(k.id)}>
            <RefreshCw size={14} aria-hidden="true" className={clsx(check.isPending && "animate-spin")} /> Check sources
          </Button>
        )}
        {more.actions}
        {inUse && (
          <Button variant="ghost" aria-label={`Dispute K${k.number}`} title="Say it is wrong" onClick={() => setDisputing(true)}>
            <Flag size={14} aria-hidden="true" /> Dispute
          </Button>
        )}
        {proposed ? (
          <>
            <Button variant="ghost" disabled={!!blocked} title={blocked ?? undefined} onClick={() => setEditing(true)}>
              <Pencil size={14} aria-hidden="true" /> Edit
            </Button>
            {canReview ? (
              <>
                <Button disabled={review.isPending} onClick={async () => {
                  if (await ask({ title: `Reject K${k.number}?`, text: "Agents no longer get it. It stays under All, marked rejected, until someone deletes it.", confirm: "Reject" })) review.mutate({ ids: [k.id], accept: false });
                }}>
                  <X size={14} aria-hidden="true" /> Reject
                </Button>
                <Button variant="primary" disabled={review.isPending} onClick={() => review.mutate({ ids: [k.id], accept: true })}>
                  <Check size={14} aria-hidden="true" /> Accept
                </Button>
              </>
            ) : (
              <p className="self-center text-[12px] text-subtle">The project's reviewers accept or reject it.</p>
            )}
          </>
        ) : (
          <>
            <Button variant="ghost" aria-label={`Delete K${k.number}`} title="Delete" onClick={() => void del()}>
              <Trash2 size={14} aria-hidden="true" /> Delete
            </Button>
            <Button variant="ghost" disabled={!!blocked} title={blocked ?? undefined} onClick={() => setEditing(true)}>
              <Pencil size={14} aria-hidden="true" /> Edit
            </Button>
          </>
        )}
      </div>
      {editing && <KnowledgeDialog projectId={projectId} settings={settings} entry={k} onClose={() => setEditing(false)} />}
      {disputing && <DisputeDialog projectId={projectId} entry={k} onClose={() => setDisputing(false)} />}
    </li>
  );
}

/** An open dispute about the entry, and how a person settles it. */
function DisputeLine({ projectId, entry: k, dispute: d, onSettled }: { projectId: string; entry: Knowledge; dispute: Dispute; onSettled?: (text: string) => void }) {
  const settle = useSettleDispute(projectId);
  const [note, setNote] = useState<string | null>(null);
  const said = d.knowledge_id === k.id ? (d.against_number ? `K${d.against_number} says otherwise` : "it is wrong") : `it contradicts K${d.number}`;

  const settled = (how: Settle) =>
    how === "keep_both"
      ? `Settled: K${d.number} and K${d.against_number} both hold, as your note says.`
      : how === "end_disputed"
        ? `Settled: K${d.number} is no longer true. It stays under All, no longer given to agents.`
        : how === "keep_other"
          ? `Settled: K${d.against_number} holds. K${d.number} is replaced: under All, no longer given to agents.`
          : d.against_number
            ? `Settled: K${d.number} holds. K${d.against_number} is replaced: under All, no longer given to agents.`
            : `Settled: K${d.number} holds.`;

  // The promise, not onSuccess: the card may leave the list before the mutation's callbacks run.
  const go = (how: Settle) =>
    void settle
      .mutateAsync({ id: d.id, settle: { how, note: note?.trim() || undefined } })
      .then(() => onSettled?.(settled(how)))
      .catch(() => undefined);

  return (
    <div role="group" aria-label={`Dispute about K${d.number}`} className="flex flex-col gap-2 rounded-lg border border-waiting/30 bg-waiting-soft/40 px-2.5 py-2 text-[12.5px]">
      <p className="text-fg-2 [overflow-wrap:anywhere]">
        <Flag size={12} aria-hidden="true" className="mr-1 inline text-[#f5d59a]" />
        {authorName(d.raised_by)} says {said}: {d.reason}
      </p>
      {d.source && d.source.kind !== "person" && (
        <p className="text-[12px] text-muted [overflow-wrap:anywhere]">
          Per {kindOf(d.source.kind).label.toLowerCase()}:{" "}
          {d.source.url ? (
            <a href={d.source.url} target="_blank" rel="noreferrer" className="text-accent hover:underline">
              {d.source.reference}
            </a>
          ) : (
            <span className="font-mono">{d.source.reference}</span>
          )}
          {d.source.quote && ` “${d.source.quote}”`}
        </p>
      )}
      {note !== null && (
        <Input aria-label="Where each holds" placeholder="Where each holds, e.g. K1 for the API, K2 for the web" value={note} onChange={(e) => setNote(e.target.value)} autoFocus />
      )}
      <ErrorText error={settle.error} />
      {d.against_number && <p className="text-[12px] text-subtle">The one that doesn't hold is replaced: kept under All, no longer given to agents.</p>}
      <div className="flex flex-wrap justify-end gap-2">
        {d.against_number ? (
          <>
            <Button disabled={settle.isPending} onClick={() => go("keep_disputed")} title={`K${d.against_number} is replaced by K${d.number}: kept in All, no longer given to agents`}>
              K{d.number} holds
            </Button>
            <Button disabled={settle.isPending} onClick={() => go("keep_other")} title={`K${d.number} is replaced by K${d.against_number}: kept in All, no longer given to agents`}>
              K{d.against_number} holds
            </Button>
            {note === null ? (
              <Button variant="ghost" onClick={() => setNote("")}>
                Both hold…
              </Button>
            ) : (
              <Button variant="primary" disabled={settle.isPending || !note.trim()} onClick={() => go("keep_both")}>
                Both hold
              </Button>
            )}
          </>
        ) : (
          <>
            <Button disabled={settle.isPending} onClick={() => go("end_disputed")} title={`K${d.number} is kept, marked as no longer true`}>
              No longer true
            </Button>
            <Button variant="primary" disabled={settle.isPending} onClick={() => go("keep_disputed")}>
              <Check size={14} aria-hidden="true" /> K{d.number} holds
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

/** A person says an entry is wrong: another entry says otherwise, or in their own words. */
function DisputeDialog({ projectId, entry: k, onClose }: { projectId: string; entry: Knowledge; onClose: () => void }) {
  const dispute = useDisputeKnowledge(projectId);
  const [reason, setReason] = useState("");
  const [against, setAgainst] = useState("");
  const number = Number(against.replace(/^k/i, "")) || undefined;

  return (
    <Dialog open onClose={onClose} title={`Dispute K${k.number}`}>
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          dispute.mutate({ id: k.id, dispute: { reason, against: number } }, { onSuccess: onClose });
        }}
      >
        <p className="text-[12.5px] text-subtle">Agents see it as disputed until someone settles it here.</p>
        <Field label="Why it is wrong" htmlFor="dispute-reason">
          <Textarea id="dispute-reason" rows={3} value={reason} onChange={(e) => setReason(e.target.value)} required autoFocus />
        </Field>
        <Field label="An entry that says otherwise (optional)" htmlFor="dispute-against" hint="Its number, e.g. K12">
          <Input id="dispute-against" value={against} onChange={(e) => setAgainst(e.target.value)} placeholder="K12" className="max-w-32" />
        </Field>
        <ErrorText error={dispute.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={!reason.trim() || dispute.isPending}>
            Dispute
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function SourceLine({ projectId, entry, position, source: s }: { projectId: string; entry: Knowledge; position: number; source: KnowledgeSource }) {
  const { icon: Icon, label } = kindOf(s.kind);
  const [showing, setShowing] = useState(false);
  const change = useQuery({ ...sourceChangeQuery(projectId, entry.id, position, s.checked_at), enabled: showing && s.check === "changed" });

  return (
    <li className="flex min-w-0 items-start gap-2 text-[12.5px] text-fg-2">
      <Icon size={14} className="mt-0.5 shrink-0 text-subtle" aria-label={label} />
      <div className="min-w-0 flex-1">
        {s.url ? (
          <a href={s.url} target="_blank" rel="noreferrer" className="text-accent [overflow-wrap:anywhere] hover:underline">
            {s.reference}
          </a>
        ) : (
          <span className="font-mono text-[12px] [overflow-wrap:anywhere]">{s.reference}</span>
        )}
        {s.commit && <span className="ml-1.5 font-mono text-[11px] text-subtle">@{s.commit.slice(0, 8)}</span>}
        {s.check === "fresh" && s.checked_at && (
          <span className="ml-1.5 inline-flex items-center gap-0.5 align-middle text-[11px] text-subtle" title={`Says the same as when it was written (checked ${ago(s.checked_at)})`}>
            <CircleCheck size={11} aria-hidden="true" />
            <span className="sr-only">Unchanged</span>
          </span>
        )}
        {s.check === "gone" && <span className="ml-1.5 text-[11.5px] text-[#f5d59a]">⚠ Gone: it isn't there any more</span>}
        {s.check === "changed" && (
          <>
            <span className="ml-1.5 text-[11.5px] text-[#f5d59a]">⚠ Changed</span>
            <button type="button" aria-expanded={showing} onClick={() => setShowing(!showing)} className="ml-1.5 text-[11.5px] text-accent hover:underline">
              {showing ? "Hide the change" : "Show the change"}
            </button>
          </>
        )}
        {s.checked_commit && s.checked_at && s.check !== "unchecked" && (
          <span className="ml-1.5 text-[11px] text-subtle" title={`Compared with the base branch at this commit, ${ago(s.checked_at)}`}>
            checked at <span className="font-mono">{s.checked_commit.slice(0, 8)}</span>
          </span>
        )}
        {s.note && <p className="text-[11.5px] text-subtle [overflow-wrap:anywhere]">{s.note}</p>}
        {s.quote && <blockquote className="mt-0.5 border-l-2 border-line pl-2 text-[12px] text-muted [overflow-wrap:anywhere]">{s.quote}</blockquote>}
        {showing && (
          <div aria-label="What changed" className="mt-1 max-h-72 overflow-auto rounded-md border border-line bg-panel py-1 font-mono text-[11.5px]">
            <ErrorText error={change.error} />
            {change.data?.lines.length === 0 && <p className="px-2 text-subtle">Stithy didn't keep the text to compare.</p>}
            {change.data && <DiffLines lines={change.data.lines} />}
          </div>
        )}
      </div>
    </li>
  );
}

/** A source's lines as they were and are, line by line. */
export function DiffLines({ lines }: { lines: DiffLine[] }) {
  return lines.map((l, i) => (
    <div
      key={i}
      className={clsx(
        "px-2 break-words whitespace-pre-wrap",
        l.op === "removed" && "bg-danger/10 text-danger",
        l.op === "added" && "bg-done/10 text-done",
        l.op === "same" && "text-muted",
        l.op === "gap" && "text-subtle italic",
      )}
    >
      {l.op === "removed" ? "− " : l.op === "added" ? "+ " : l.op === "gap" ? "… " : "  "}
      {l.text}
    </div>
  ));
}

/** A new entry, or a change to one (a proposal can be accepted with the change). */
export function KnowledgeDialog({
  projectId,
  settings,
  entry,
  topics = [],
  onClose,
}: {
  projectId: string;
  settings: KnowledgeSettings;
  entry?: Knowledge;
  /** The project's topics, to pick from. */
  topics?: string[];
  onClose: () => void;
}) {
  const [draft, setDraft] = useState<KnowledgeInput>(() =>
    entry
      ? { title: entry.title, body: entry.body, category: entry.category, tags: entry.tags, topic: entry.topic ?? undefined, label: entry.label, sources: entry.sources }
      : { title: "", body: "", category: settings.categories[0] ?? "", tags: [], label: settings.default_label, sources: [] },
  );

  // An organisation's policy may raise labels to a floor.
  const floor = useQuery(knowledgeQuery(projectId)).data?.min_label ?? "public";
  const rank = (l: Label) => labels.findIndex((x) => x.label === l);
  const add = useAddKnowledge(projectId);
  const edit = useEditKnowledge(projectId);
  const review = useReviewKnowledge(projectId);
  const busy = add.isPending || edit.isPending || review.isPending;
  const set = <K extends keyof KnowledgeInput>(key: K, value: KnowledgeInput[K]) => setDraft((d) => ({ ...d, [key]: value }));
  const setSource = (i: number, change: Partial<KnowledgeSource>) => set("sources", draft.sources.map((s, j) => (j === i ? { ...s, ...change } : s)));
  const ready = draft.title.trim() && draft.body.trim();
  const long = draft.body.trim().length > settings.max_chars;

  const save = async (accept: boolean) => {
    // Empty source rows are left out.
    const input = { ...draft, sources: draft.sources.filter((s) => s.reference.trim() || s.url?.trim() || s.quote?.trim()) };

    if (!entry) await add.mutateAsync(input);
    else {
      await edit.mutateAsync({ id: entry.id, input });

      if (accept) await review.mutateAsync({ ids: [entry.id], accept: true });
    }

    onClose();
  };

  return (
    <Dialog open onClose={onClose} title={entry ? `Edit K${entry.number}` : "Add knowledge"}>
      <form
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          void save(false).catch(() => undefined);
        }}
      >
        <p className="text-[12px] text-subtle">{settings.guidelines}</p>
        <Field label="Title" htmlFor="knowledge-title" hint="The fact in one line.">
          <Input id="knowledge-title" value={draft.title} onChange={(e) => set("title", e.target.value)} maxLength={120} required autoFocus />
        </Field>
        <Field label="Text" htmlFor="knowledge-body" hint={`A few sentences (Markdown). Agents may propose at most ${settings.max_chars} characters.`}>
          <Textarea id="knowledge-body" value={draft.body} onChange={(e) => set("body", e.target.value)} rows={5} required />
        </Field>
        {long && <p className="text-[12px] text-[#ffb98a]">Longer than agents may write ({draft.body.trim().length} of {settings.max_chars}).</p>}
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Category" htmlFor="knowledge-category">
            <Select id="knowledge-category" value={draft.category} onChange={(e) => set("category", e.target.value)}>
              {settings.categories.map((c) => (
                <option key={c} value={c}>
                  {c}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Tags" htmlFor="knowledge-tags">
            <LabelEditor id="knowledge-tags" noun="tag" value={draft.tags} onChange={(tags) => set("tags", tags)} />
          </Field>
          <Field label="Topic" htmlFor="knowledge-topic" hint="A feature or area it belongs to (optional).">
            {/* Enter picks a topic, as in Tags; it doesn't save the entry half done. */}
            <Input
              id="knowledge-topic"
              list="knowledge-topics"
              value={draft.topic ?? ""}
              onChange={(e) => set("topic", e.target.value || undefined)}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.preventDefault();
              }}
              maxLength={40}
            />
            <datalist id="knowledge-topics">
              {topics.map((t) => (
                <option key={t} value={t} />
              ))}
            </datalist>
          </Field>
          <Field
            label="Label"
            htmlFor="knowledge-label"
            hint={`${labelOf(draft.label ?? settings.default_label).hint}${floor !== "public" ? `. Your organisation's policy: at least ${labelOf(floor).name}` : ""}`}
          >
            <Select id="knowledge-label" value={draft.label ?? settings.default_label} onChange={(e) => set("label", labels.find((l) => l.label === e.target.value)?.label)}>
              {/* Below the policy's floor: not offered (a phone's picker shows disabled ones as choices). */}
              {labels.flatMap((l) =>
                rank(l.label) >= rank(floor) || l.label === (draft.label ?? settings.default_label)
                  ? [
                      <option key={l.label} value={l.label}>
                        {l.name}
                      </option>,
                    ]
                  : [],
              )}
            </Select>
          </Field>
        </div>
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-[13px] font-medium text-fg-2">Sources</legend>
          {draft.sources.length === 0 && <p className="text-[12px] text-subtle">None given: you are its source.</p>}
          {draft.sources.map((s, i) => (
            <div key={i} className="flex flex-wrap items-center gap-2 rounded-lg border border-line p-2">
              <Select aria-label="Kind" value={s.kind} /* SAFETY: the options are the source kinds. */ onChange={(e) => setSource(i, { kind: e.target.value as SourceKind })} className="!w-auto">
                {sourceKinds.map((k) => (
                  <option key={k.kind} value={k.kind}>
                    {k.label}
                  </option>
                ))}
              </Select>
              <Input aria-label="What it is" placeholder={kindOf(s.kind).hint} value={s.reference} onChange={(e) => setSource(i, { reference: e.target.value })} className="min-w-0 flex-1 basis-40" />
              <Input aria-label="Link" placeholder="https://… (optional)" value={s.url ?? ""} onChange={(e) => setSource(i, { url: e.target.value || undefined })} className="min-w-0 flex-1 basis-40" />
              <Button variant="ghost" aria-label="Remove source" title="Remove" onClick={() => set("sources", draft.sources.filter((_, j) => j !== i))}>
                <X size={14} aria-hidden="true" />
              </Button>
              <Input
                aria-label="Quote"
                placeholder="Quote (optional): the words it rests on, as they stand"
                maxLength={600}
                value={s.quote ?? ""}
                onChange={(e) => setSource(i, { quote: e.target.value || undefined })}
                className="min-w-0 basis-full"
              />
            </div>
          ))}
          <Button variant="ghost" className="self-start" onClick={() => set("sources", [...draft.sources, { kind: "url", reference: "", check: "unchecked" }])}>
            <Plus size={14} aria-hidden="true" /> Add a source
          </Button>
        </fieldset>
        <DialogFooter>
          <ErrorText error={add.error ?? edit.error ?? review.error} />
          <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant={entry?.state === "proposed" ? "secondary" : "primary"} disabled={!ready || busy}>
            Save
          </Button>
          {entry?.state === "proposed" && (
            <Button variant="primary" disabled={!ready || busy} onClick={() => void save(true).catch(() => undefined)}>
              Save and accept
            </Button>
          )}
          </div>
        </DialogFooter>
      </form>
    </Dialog>
  );
}
