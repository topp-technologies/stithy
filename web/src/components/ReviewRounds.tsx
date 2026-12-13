import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Bot, CheckCircle2, CircleAlert, FileCode, FileText, Hand } from "lucide-react";

import type { ReplyKind, ReviewComment, RoundView } from "../api";
import { isLater, useAsOf } from "../asOf";
import { roundsQuery, sessionsQuery } from "../queries";
import { highlightLines } from "../highlight";
import { KeptDiffView } from "./ChangesView";
import { Dialog } from "./Dialog";
import { Markdown } from "./Markdown";

/**
 * A task's review rounds: each reviewer verdict with its written review and
 * line comments, grouped by series (a series ends with an approval or when
 * the round limit hands the task to a person). Comments show whether their
 * code changed since: probably addressed.
 */
export function ReviewRounds({
  projectId,
  taskId,
  onOpenChanges,
  onOpenDocument,
  only,
}: {
  projectId: string;
  taskId: string;
  onOpenChanges: () => void;
  onOpenDocument: (name: string) => void;
  /** Just this round. */
  only?: string;
}) {
  const rounds = useQuery(roundsQuery(taskId));
  const sessions = useQuery(sessionsQuery(projectId));
  const all = rounds.data ?? [];
  const number = (id: string | null) => sessions.data?.sessions.find((s) => s.id === id)?.number;

  // Series of all rounds, so the end of a series shows only under its real last round.
  const series = [...new Set(all.map((r) => `${r.loop}:${r.series}`))].flatMap((key) => {
    const rounds = all.filter((r) => `${r.loop}:${r.series}` === key);

    return !only || rounds.some((r) => r.id === only) ? [rounds] : [];
  });

  if (series.length === 0) return null;

  return (
    <section aria-label="Review rounds" className={clsx("flex flex-col gap-3", !only && "mt-6")}>
      {!only && <h2 className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle">REVIEW ROUNDS</h2>}
      {series.map((rs, i) => {
        const last = rs[rs.length - 1]!;
        const shown = only ? rs.filter((r) => r.id === only) : rs;

        return (
          <div key={i} className="flex flex-col gap-1.5">
            {series.length > 1 && !only && <p className="text-[12px] text-subtle">Review {i + 1}</p>}
            <ol className="flex flex-col overflow-hidden rounded-xl border border-line" aria-label={`Review ${i + 1}`}>
              {shown.map((r) => (
                <Round
                  open={!!only}
                  key={r.id}
                  projectId={projectId}
                  round={r}
                  reviewer={number(r.reviewer_session_id)}
                  onOpenChanges={onOpenChanges}
                  onOpenDocument={onOpenDocument}
                />
              ))}
              {only && shown[0] !== last ? null : last.verdict === "approved" ? (
                <li className="flex items-center gap-2 bg-[#13281f]/50 px-4 py-2 text-[12.5px] text-done">
                  <CheckCircle2 size={14} aria-hidden="true" /> Approved after {plural(rs.length, "round")}
                </li>
              ) : last.handed_over ? (
                <li className="flex items-center gap-2 bg-waiting-soft/40 px-4 py-2 text-[12.5px] text-waiting">
                  <Hand size={14} aria-hidden="true" /> Round limit reached: a person took over
                </li>
              ) : (
                <li className="px-4 py-2 text-[12.5px] text-subtle">In progress: the builder is working on round {last.number}'s review</li>
              )}
            </ol>
          </div>
        );
      })}
    </section>
  );
}

function Round({
  open,
  projectId,
  round: r,
  reviewer,
  onOpenChanges,
  onOpenDocument,
}: {
  open: boolean;
  projectId: string;
  round: RoundView;
  reviewer: number | undefined;
  onOpenChanges: () => void;
  onOpenDocument: (name: string) => void;
}) {
  const changed = r.comments.filter((c) => c.code_changed_at !== null).length;
  const minutes = Math.max(1, Math.round((r.ended_at - r.started_at) / 60));

  const facts = [
    r.verdict === "approved" ? "Approved" : "Changes requested",
    reviewer !== undefined ? `by agent #${reviewer}` : null,
    r.comments.length ? `${plural(r.comments.length, "comment")}${r.verdict === "changes" ? `, ${changed} changed since` : ""}` : null,
    `${minutes} min`,
  ].filter(Boolean);

  return (
    <li className="border-b border-line last:border-b-0">
      <details className="group" open={open || undefined}>
        <summary className="flex min-h-11 cursor-pointer list-none items-center gap-3 px-4 py-2 hover:bg-surface-2/50">
          <span className="font-mono text-[12px] text-subtle">
            {r.number}
            {r.limit ? `/${r.limit}` : ""}
          </span>
          <span className={clsx("size-2 shrink-0 rounded-full", r.verdict === "approved" ? "bg-done" : "bg-waiting")} aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate text-[13.5px]">
            Round {r.number}
            {r.limit ? ` of ${r.limit}` : ""} · <span className="text-muted">{facts.join(" · ")}</span>
          </span>
        </summary>
        <div className="flex flex-col gap-3 border-t border-line bg-surface/40 px-4 py-3">
          {r.review.trim() ? (
            <Markdown className="text-[13.5px]">{r.review}</Markdown>
          ) : (
            <p className="text-[12.5px] text-subtle">No written review.</p>
          )}
          {r.comments.length > 0 && (
            <ul className="flex flex-col gap-2" aria-label="Line comments">
              {r.comments.map((c) => (
                <RoundComment
                  key={c.id}
                  projectId={projectId}
                  round={r.number}
                  comment={c}
                  sent={r.verdict === "changes"}
                  onOpen={onOpenChanges}
                />
              ))}
            </ul>
          )}
          {r.summary_version !== null && (
            <button
              type="button"
              onClick={() => onOpenDocument("summary")}
              className="flex w-fit items-center gap-1.5 text-[12.5px] text-accent hover:underline"
            >
              <FileText size={13} aria-hidden="true" /> The builder's summary (v{r.summary_version})
            </button>
          )}
        </div>
      </details>
    </li>
  );
}

const ANSWER: Record<ReplyKind, string> = { fixed: "Fixed", wont_fix: "Won't fix", question: "Question" };

function RoundComment({
  projectId,
  round,
  comment: c,
  sent,
  onOpen,
}: {
  projectId: string;
  round: number;
  comment: ReviewComment;
  sent: boolean;
  onOpen: () => void;
}) {
  const [then, setThen] = useState(false);
  const changed = c.code_changed_at !== null;
  // On a moment of the past (a timeline entry): as it stood then, what came later greyed out.
  const asOf = useAsOf();
  const resolvedLater = isLater(asOf, c.resolved_at);
  // What the builder last said it did with it.
  const answer = [...c.replies].reverse().find((r) => r.kind !== null && !isLater(asOf, r.created_at))?.kind ?? null;
  const where = `${c.path}:${c.end_line !== null ? `${c.line}-${c.end_line}` : c.line}`;

  return (
    <li className="rounded-lg border border-line bg-surface px-3 py-2">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11.5px]">
        <Bot size={12} className="text-[#c49bff]" aria-hidden="true" />
        <button
          type="button"
          onClick={() => setThen(true)}
          title="The code as it was in this round"
          className="flex items-center gap-1 font-mono text-fg-2 hover:text-accent hover:underline"
        >
          <FileCode size={12} aria-hidden="true" />
          {where}
        </button>
        {c.resolved_at !== null && !resolvedLater ? (
          <span className="text-done">· resolved</span>
        ) : answer ? (
          <span className={answer === "fixed" ? "text-working" : "text-waiting"}>· answered: {ANSWER[answer]}</span>
        ) : (
          sent &&
          (changed ? (
            <span className="text-working">· changed since: probably addressed</span>
          ) : (
            <span className="inline-flex items-center gap-1 text-waiting">
              · <CircleAlert size={11} aria-hidden="true" /> open, not answered
            </span>
          ))
        )}
      </div>
      {c.line_text.trim() && (
        <button type="button" onClick={() => setThen(true)} className="mt-1 block w-full text-left" aria-label={`Show ${where} as it was`}>
          <Snippet code={c.line_text} path={c.path} first={c.side === "new" ? c.line : null} />
        </button>
      )}
      <Markdown className="mt-1 text-[13px] text-fg-2">{c.body}</Markdown>
      {c.replies.map((r) => (
        <div
          key={r.id}
          title={isLater(asOf, r.created_at) ? "After this moment" : undefined}
          className={clsx("mt-1.5 border-l-2 border-line pl-2.5 text-[12.5px] text-muted", isLater(asOf, r.created_at) && "opacity-45")}
        >
          {isLater(asOf, r.created_at) && <span className="mr-1.5 rounded border border-line px-1 font-mono text-[10px] tracking-wide uppercase">later</span>}
          {r.kind && <span className="mr-1.5 font-medium text-fg-2">{ANSWER[r.kind]}:</span>}
          {r.body.split("\n")[0]}
        </div>
      ))}
      {resolvedLater && <p className="mt-1.5 text-[12px] text-subtle opacity-60">Resolved later</p>}
      <Dialog open={then} onClose={() => setThen(false)} title={`${c.path} in round ${round}`} huge>
        {then && (
          <KeptDiffView
            projectId={projectId}
            worktreeId={c.worktree_id}
            comment={c}
            onShowCurrent={() => {
              setThen(false);
              onOpen();
            }}
          />
        )}
      </Dialog>
    </li>
  );
}

/** Commented lines, highlighted like the diff, numbered from `first`. */
function Snippet({ code, path, first }: { code: string; path: string; first: number | null }) {
  const [html, setHtml] = useState<string[] | null>(null);
  useEffect(() => {
    let current = true;
    highlightLines(code, path).then(
      (h) => current && setHtml(h),
      () => {},
    );

    return () => {
      current = false;
    };
  }, [code, path]);
  const lines = code.split("\n");

  return (
    <div className="hljs max-h-32 overflow-auto rounded-md bg-[#0d0c0a] py-1 font-mono text-[12px] leading-relaxed hover:ring-1 hover:ring-line-strong">
      {lines.map((text, i) => (
        <div key={i} className="flex">
          {first !== null && (
            <span className="w-10 shrink-0 pr-2 text-right text-subtle select-none" aria-hidden="true">
              {first + i}
            </span>
          )}
          {html?.[i] !== undefined ? (
            <code className="min-w-0 flex-1 pr-2.5 whitespace-pre-wrap text-fg-2 [overflow-wrap:anywhere]" dangerouslySetInnerHTML={{ __html: html[i] || " " }} />
          ) : (
            <code className="min-w-0 flex-1 pr-2.5 whitespace-pre-wrap text-fg-2 [overflow-wrap:anywhere]">{text || " "}</code>
          )}
        </div>
      ))}
    </div>
  );
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
