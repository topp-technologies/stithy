import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Bot, CheckCircle2, ExternalLink, FileCode, GitPullRequest, Hammer, RefreshCw } from "lucide-react";

import type { CommentAction, PrComment, Task } from "../api";
import { prCommentsQuery, useCheckPullRequest, useDecidePrComment } from "../queries";
import { Markdown } from "./Markdown";
import { Button, ErrorText, Textarea } from "./ui";

const actions: { value: CommentAction; label: string }[] = [
  { value: "change", label: "Change code" },
  { value: "reply", label: "Only reply" },
  { value: "skip", label: "Skip" },
];

/** What happens with a comment: the user's decision, else the agent's recommendation. */
const effective = (c: PrComment) => c.action ?? c.recommendation;
const isOpen = (c: PrComment) => !c.ours && c.done_at == null;

/** A conversation on the pull request: a comment and what was said under it, oldest first. */
interface Thread {
  key: string;
  comments: PrComment[];
}

/** The comments by thread, in the order each thread began. */
function threads(list: PrComment[]): Thread[] {
  const byId = new Map(list.map((c) => [c.external_id, c]));

  // The forge's thread, else that of the comment it answers (Stithy's reply in a conversation).
  const keyOf = (c: PrComment) => {
    let at = c;

    for (let i = 0; i < 50 && !at.thread && at.in_reply_to && byId.has(at.in_reply_to); i++) at = byId.get(at.in_reply_to)!;

    return at.thread ?? at.external_id;
  };

  const out = new Map<string, Thread>();

  for (const c of list) {
    const key = keyOf(c);
    const thread = out.get(key) ?? { key, comments: [] };
    thread.comments.push(c);
    out.set(key, thread);
  }

  return [...out.values()];
}

/** The thread's newest open comment not yet with the builder: what is decided there goes for the whole thread. */
const decider = (t: Thread) => t.comments.findLast((c) => isOpen(c) && c.sent_at == null);

/** Where a thread stands: resolved on the forge, waiting for you or the builder, or answered. */
function threadState(t: Thread) {
  const open = t.comments.filter(isOpen);

  if (open.some((c) => c.sent_at != null)) return { label: "With the builder", tone: "text-working" };

  if (t.comments.some((c) => c.resolved)) return { label: "Resolved on the forge", tone: "text-done" };

  if (open.length > 0) return { label: "Open", tone: "text-waiting" };

  if (t.comments.at(-1)?.ours) return { label: "Answered", tone: "text-working" };

  if (t.comments.every((c) => c.verdict === "approved")) return { label: "Approved", tone: "text-done" };

  return { label: "Skipped", tone: "text-subtle" };
}

/**
 * What reviewers said on the task's pull request, by thread: what was said
 * so far, and each open comment with the triage agent's reading, and the user's choice of what happens with it
 * (change the code, only reply, skip) and the reply to post. The workflow's
 * buttons then hand the changes to the builder or post the replies.
 */
export function PullRequestComments({ task }: { task: Task }) {
  const comments = useQuery(prCommentsQuery(task.id));
  const check = useCheckPullRequest(task.id);

  const pr = task.links
    .filter((l) => l.kind === "pull_request" && l.provider !== "web")
    .sort((a, b) => b.created_at - a.created_at)[0];

  const list = comments.data ?? [];

  if (!pr && list.length === 0) return null;
  const open = list.filter(isOpen);
  const all = threads(list);
  const waiting = all.filter((t) => t.comments.some(isOpen));
  const done = all.filter((t) => !t.comments.some(isOpen));

  const deciders = waiting.flatMap((t) => decider(t) ?? []);

  const counts = actions.flatMap((a) => {
    const n = deciders.filter((c) => effective(c) === a.value).length;

    return n > 0 ? [{ ...a, n }] : [];
  });

  const withBuilder = open.filter((c) => c.sent_at != null).length;

  return (
    <section aria-labelledby="pr-heading" className="mt-6 flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 id="pr-heading" className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle">
          PULL REQUEST
        </h2>
        {pr && (
          <a href={pr.url} target="_blank" rel="noreferrer" className="flex min-w-0 items-center gap-1.5 text-[13px] text-fg-2 hover:text-fg">
            <GitPullRequest size={13} aria-hidden="true" className="shrink-0" />
            <span className="truncate">
              {pr.external_id} · {pr.state}
            </span>
            <ExternalLink size={11} aria-hidden="true" className="shrink-0 text-subtle" />
          </a>
        )}
        {pr && (pr.state === "open" || pr.state === "draft") && (
          <Button variant="ghost" className="ml-auto !h-8 !px-2 text-[12px]" onClick={() => check.mutate()} disabled={check.isPending}>
            <RefreshCw size={13} aria-hidden="true" className={clsx(check.isPending && "animate-spin")} /> Check now
          </Button>
        )}
      </div>
      <ErrorText error={check.error} />
      {open.length === 0 ? (
        <p className="text-[13px] text-subtle">
          {list.length === 0 ? "No comments yet. Stithy looks at the pull request every minute." : "Nothing open: every thread was dealt with."}
        </p>
      ) : (
        <>
          {(counts.length > 0 || withBuilder > 0) && (
            <p aria-label="Decisions so far" className="text-[12.5px] text-muted">
              {[...counts.map((a) => `${a.n} × ${a.label.toLowerCase()}`), withBuilder ? `${withBuilder} with the builder` : ""]
                .filter(Boolean)
                .join(" · ")}
            </p>
          )}
          <ol aria-label="Open threads" className="flex flex-col gap-2">
            {waiting.map((t) => (
              <ThreadCard key={t.key} taskId={task.id} thread={t} />
            ))}
          </ol>
        </>
      )}
      {done.length > 0 && (
        <details className="text-[13px]">
          <summary className="cursor-pointer py-1 text-subtle max-sm:min-h-11 max-sm:py-3">
            {done.length === 1 ? "1 thread dealt with" : `${done.length} threads dealt with`}
          </summary>
          <ul aria-label="Threads dealt with" className="mt-2 flex flex-col gap-1.5">
            {done.map((t) => {
              const [first] = t.comments;
              const state = threadState(t);
              const answer = [...t.comments].reverse().find((c) => c.ours);

              return (
                <li key={t.key} className="flex gap-2 text-muted">
                  <CheckCircle2 size={14} aria-hidden="true" className={clsx("mt-0.5 shrink-0", state.tone)} />
                  <span className="min-w-0">
                    <span className="text-fg-2">{first!.author}</span>
                    {first!.verdict === "approved" ? ` approved${first!.body.trim() ? `: ${firstLine(first!.body)}` : ""}` : `: ${firstLine(first!.body)}`}
                    <span className={clsx("ml-1.5 text-[12px]", state.tone)}>· {state.label}</span>
                    {answer && <span className="block text-subtle">Replied: {firstLine(answer.body)}</span>}
                  </span>
                </li>
              );
            })}
          </ul>
        </details>
      )}
    </section>
  );
}

/** A thread with an open comment: what was said, in order; decided once, at its newest open comment. */
function ThreadCard({ taskId, thread: t }: { taskId: string; thread: Thread }) {
  const [first] = t.comments;
  const state = threadState(t);
  const deciding = decider(t);
  const place = t.comments.find((c) => c.path);

  return (
    <li className="flex flex-col gap-2 rounded-xl border border-line bg-panel/60 p-3">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12px]">
        {place?.path && (
          <span className="flex min-w-0 items-center gap-1 font-mono text-[11.5px] text-muted">
            <FileCode size={12} aria-hidden="true" className="shrink-0" />
            <span className="truncate">
              {place.path}
              {place.line != null ? `:${place.line}` : ""}
            </span>
          </span>
        )}
        <span className={state.tone}>{state.label}</span>
        {first?.url && (
          <a
            href={first.url}
            target="_blank"
            rel="noreferrer"
            className="ml-auto flex items-center justify-center text-subtle hover:text-fg max-sm:size-11"
            aria-label="Open on the forge"
          >
            <ExternalLink size={13} aria-hidden="true" />
          </a>
        )}
      </div>
      <ol aria-label="Thread" className="flex flex-col gap-2">
        {t.comments.map((c, i) =>
          isOpen(c) && (c === deciding || c.sent_at != null) ? (
            <OpenComment key={c.id} taskId={taskId} comment={c} reply={i > 0} />
          ) : (
            <Said key={c.id} comment={c} reply={i > 0} />
          ),
        )}
      </ol>
    </li>
  );
}

/** Something said in a thread that asks for nothing (any more): a reviewer's, or Stithy's reply. */
function Said({ comment: c, reply }: { comment: PrComment; reply: boolean }) {
  return (
    <li className={clsx("flex flex-col gap-0.5", reply && "border-l-2 border-line pl-2.5")}>
      <div className="flex flex-wrap items-center gap-x-2 text-[11.5px] text-subtle">
        <span className={clsx("inline-flex items-center gap-1 font-medium", c.ours ? "text-[#c49bff]" : "text-fg-2")}>
          {c.ours && <Bot size={12} aria-hidden="true" />}
          {c.ours && c.author !== "Stithy" ? `Stithy (${c.author})` : c.author}
        </span>
        {c.verdict === "approved" && <span className="text-done">approved</span>}
        {!c.ours && c.done_at != null && c.action === "skip" && <span>skipped</span>}
      </div>
      {c.body.trim() && <Markdown className="text-[13px] text-muted">{c.body}</Markdown>}
      {isOpen(c) && c.assessment && (
        <p className="flex gap-2 rounded-lg bg-surface/60 px-2.5 py-1.5 text-[12px] text-muted">
          <Bot size={12} aria-hidden="true" className="mt-0.5 shrink-0 text-working" />
          <Markdown className="min-w-0">{c.assessment}</Markdown>
        </p>
      )}
    </li>
  );
}

function OpenComment({ taskId, comment: c, reply: answering }: { taskId: string; comment: PrComment; reply: boolean }) {
  const decide = useDecidePrComment(taskId);
  const [reply, setReply] = useState(c.reply ?? "");
  useEffect(() => setReply(c.reply ?? ""), [c.reply]);
  const chosen = effective(c);
  const save = (action: CommentAction | null, text = reply) => decide.mutate({ id: c.id, action, reply: text });
  const sent = c.sent_at != null;

  return (
    <li aria-label={`Comment by ${c.author}`} className={clsx("flex flex-col gap-2", answering && "border-l-2 border-line pl-2.5")}>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12.5px]">
        <span className="font-medium text-fg">{c.author}</span>
        {c.verdict === "changes_requested" && <span className="rounded-full bg-waiting-soft px-1.5 text-[11px] text-waiting">requested changes</span>}
      </div>
      {c.body.trim() && (
        <div className="text-[13.5px] text-fg-2">
          <Markdown>{c.body}</Markdown>
        </div>
      )}
      {c.assessment && (
        <p className="flex gap-2 rounded-lg bg-surface/60 px-2.5 py-1.5 text-[12.5px] text-muted">
          <Bot size={13} aria-hidden="true" className="mt-0.5 shrink-0 text-working" />
          <Markdown className="min-w-0">{c.assessment}</Markdown>
        </p>
      )}
      {sent ? (
        <p className="flex items-center gap-2 text-[12.5px] text-working">
          <Hammer size={13} aria-hidden="true" /> With the builder; the reply is posted once the change is pushed.
        </p>
      ) : (
        <div role="radiogroup" aria-label="What happens" className="grid grid-cols-3 gap-1">
          {actions.map((a) => {
            const on = chosen === a.value;
            const suggested = c.action == null && c.recommendation === a.value;

            return (
              <button
                key={a.value}
                type="button"
                role="radio"
                aria-checked={on}
                onClick={() => save(c.action === a.value ? null : a.value)}
                disabled={decide.isPending}
                className={clsx(
                  "min-h-9 rounded-lg border px-2 text-[12.5px] max-sm:min-h-11",
                  on ? "border-accent bg-accent-soft/40 text-fg" : "border-line-strong bg-surface text-fg-2 hover:bg-surface-2",
                )}
              >
                {a.label}
                {suggested && <span className="block text-[10.5px] leading-tight text-subtle">suggested</span>}
              </button>
            );
          })}
        </div>
      )}
      {chosen !== "skip" && (
        <Textarea
          aria-label={`Reply to ${c.author}`}
          rows={2}
          value={reply}
          onChange={(e) => setReply(e.target.value)}
          onBlur={() => {
            if (reply.trim() !== (c.reply ?? "").trim()) save(c.action, reply);
          }}
          placeholder={chosen === "change" ? "Reply once it's pushed, e.g. Done in {{commit}}." : "Your reply"}
          className="text-[13px]"
        />
      )}
      <ErrorText error={decide.error} />
    </li>
  );
}

function firstLine(s: string): string {
  // A reply to a general comment quotes it first ("> …"): what it says is after.
  const lines = s.split("\n").filter((l) => l.trim());
  const line = lines.find((l) => !l.trimStart().startsWith(">")) ?? lines[0] ?? "";

  return line.length > 140 ? `${line.slice(0, 140)}…` : line;
}
