import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { ChevronLeft, ChevronRight, X } from "lucide-react";

import type { StoryEntry, Task } from "../../api";
import { AsOf } from "../../asOf";
import { ChatView } from "../../components/ChatView";
import { CommitView } from "../../components/ChangesView";
import { Markdown } from "../../components/Markdown";
import { ReviewRounds } from "../../components/ReviewRounds";
import { DocumentView } from "../Task";
import { CodeAt } from "./Moment";
import { OutputView } from "./Outputs";
import { entryColor, entryOpens, entryTime, useEntryActor } from "./Story";
import clsx from "clsx";

/** One story entry in the middle of the task page, with the way to the ones before and after. */
export function Entry({
  projectId,
  task,
  entry,
  entries,
  onSelect,
  back,
  onOpenChanges,
}: {
  projectId: string;
  task: Task;
  entry: StoryEntry;
  entries: StoryEntry[];
  onSelect: (id: string | null) => void;
  /** Where closing it goes: "overview", "the timeline", ... */
  back: string;
  onOpenChanges: () => void;
}) {
  const actor = useEntryActor(projectId);
  // Only to entries with something to show: the quiet ones are read in the timeline.
  const index = entries.findIndex((e) => e.id === entry.id);
  const before = entries.slice(0, Math.max(index, 0)).findLast(entryOpens);
  const after = index < 0 ? undefined : entries.slice(index + 1).find(entryOpens);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-3 py-2 sm:px-5">
        <button
          type="button"
          aria-label="Earlier"
          disabled={!before}
          onClick={() => before && onSelect(before.id)}
          className="flex size-9 items-center justify-center rounded-lg border border-line-strong text-fg-2 hover:bg-surface-2 disabled:opacity-40"
        >
          <ChevronLeft size={16} aria-hidden="true" />
        </button>
        <button
          type="button"
          aria-label="Later"
          onClick={() => onSelect(after?.id ?? null)}
          className="flex size-9 items-center justify-center rounded-lg border border-line-strong text-fg-2 hover:bg-surface-2"
        >
          <ChevronRight size={16} aria-hidden="true" />
        </button>
        <span className="font-mono text-[12px] text-waiting">{entryTime(entry.at)}</span>
        <span aria-hidden="true" className={clsx("size-2 rounded-full", entryColor(entry))} />
        <h2 className="min-w-0 flex-1 truncate font-semibold max-sm:order-last max-sm:basis-full max-sm:whitespace-normal">
          {entry.title}
        </h2>
        <span className="text-[12.5px] text-subtle max-sm:hidden">{actor(entry)}</span>
        <button
          type="button"
          onClick={() => onSelect(null)}
          className="flex min-h-9 items-center gap-1.5 rounded-lg px-2.5 text-[13px] text-muted hover:bg-surface-2 hover:text-fg"
        >
          <X size={14} aria-hidden="true" /> Back to {back}
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-auto">
        {/* Comments' threads as they stood then: later replies and resolving greyed out. */}
        <AsOf.Provider value={entry.at}>
          <EntryBody projectId={projectId} task={task} entry={entry} onOpenChanges={onOpenChanges} onClose={() => onSelect(null)} />
        </AsOf.Provider>
      </div>
    </div>
  );
}

function EntryBody({
  projectId,
  task,
  entry,
  onOpenChanges,
  onClose,
}: {
  projectId: string;
  task: Task;
  entry: StoryEntry;
  onOpenChanges: () => void;
  /** Leaves the entry, e.g. once it was deleted. */
  onClose: () => void;
}) {
  const pad = "mx-auto w-full max-w-4xl p-4 sm:p-6";
  const { refs } = entry;
  const actor = useEntryActor(projectId);

  if (entry.kind === "document" && refs.document)
    return (
      <div className={pad}>
        <DocumentView projectId={projectId} taskId={task.id} name={refs.document} at={refs.version ?? undefined} />
      </div>
    );

  if (entry.kind === "command")
    return (
      <div className={`${pad} flex flex-col gap-3`}>
        <pre
          aria-label="The command"
          className="overflow-x-auto rounded-lg border border-line bg-surface px-3 py-2 font-mono text-[12.5px] whitespace-pre-wrap text-fg-2"
        >
          <span className="text-subtle select-none">$ </span>
          {entry.detail}
        </pre>
        {refs.output ? (
          <OutputView taskId={task.id} outputId={refs.output} onDeleted={onClose} />
        ) : (
          <p className="text-[13px] text-subtle">Its output is saved here when it ends.</p>
        )}
      </div>
    );

  if (entry.kind === "output" && refs.output)
    return (
      <div className={pad}>
        <OutputView taskId={task.id} outputId={refs.output} onDeleted={onClose} />
      </div>
    );

  if (entry.kind === "round" && refs.round)
    return <RoundEntry projectId={projectId} task={task} entry={entry} round={refs.round} session={refs.session} onOpenChanges={onOpenChanges} />;

  if (entry.kind === "commit" && refs.commit && task.worktree_id)
    return (
      <>
        {/* What the branch's history adds: an amend, or a commit an amend replaced. */}
        {entry.detail && <p className="border-b border-line px-4 py-2 text-[12.5px] text-muted sm:px-6">{entry.detail}</p>}
      <CommitView
        projectId={projectId}
        worktreeId={task.worktree_id}
        commit={{
          id: refs.commit,
          short_id: refs.commit.slice(0, 7),
          summary: entry.title,
          body: "",
          author: entry.actor,
          time: entry.at,
          pushed: false,
        }}
      />
      </>
    );

  if (refs.session)
    return (
      <div className="flex h-full min-h-[24rem] flex-col">
        <div className="flex items-center gap-2 border-b border-line px-4 py-2 text-[12.5px] text-muted sm:px-6">
          {entry.detail && <span className="min-w-0 flex-1">{entry.detail}</span>}
          <Link
            to="/p/$projectId/sessions/$sessionId"
            params={{ projectId, sessionId: refs.session }}
            className="ml-auto text-accent hover:underline"
          >
            Open the agent's session
          </Link>
        </div>
        <ChatView sessionId={refs.session} live={false} className="min-h-0 flex-1" />
      </div>
    );

  if (entry.kind === "tracker_comment")
    return (
      <div className={pad}>
        <p className="mb-3 flex flex-wrap items-center gap-x-2 text-[12.5px] text-muted">
          {/* The header leaves out who on phones: here it's what matters. */}
          <span>
            {actor(entry).replace(/ on the issue$/, "")} commented on the issue{refs.edited ? " (edited since)" : ""}
          </span>
          {refs.url && (
            <a href={refs.url} target="_blank" rel="noreferrer" className="ml-auto text-accent hover:underline">
              Open on the tracker
            </a>
          )}
        </p>
        <Markdown>{entry.detail ?? ""}</Markdown>
      </div>
    );
  // Moves, comments sent and the like: what is recorded, and the code then.
  const withCode = entry.kind === "comments" || entry.kind === "moved" || entry.kind === "workflow" || entry.kind === "question";

  return (
    <>
      {withCode && <CodeAt projectId={projectId} task={task} entry={entry} onOpenChanges={onOpenChanges} />}
      <div className={pad}>
        {entry.detail ? <Markdown>{entry.detail}</Markdown> : <p className="text-subtle">Nothing more is recorded about this step.</p>}
      </div>
    </>
  );
}

const ROUND_TABS = [
  ["round", "Review"],
  ["code", "Code then"],
  ["conversation", "Conversation"],
] as const;

/** A review round: the round, the code it looked at and the reviewer's conversation, one tab each. */
function RoundEntry({
  projectId,
  task,
  entry,
  round,
  session,
  onOpenChanges,
}: {
  projectId: string;
  task: Task;
  entry: StoryEntry;
  round: string;
  session: string | null;
  onOpenChanges: () => void;
}) {
  // Kept while stepping to the round before or after, to compare them.
  const [tab, setTab] = useState<(typeof ROUND_TABS)[number][0]>("round");
  const tabs = ROUND_TABS.filter(([t]) => t !== "conversation" || session);
  const shown = tabs.some(([t]) => t === tab) ? tab : "round";

  return (
    <div className="flex h-full flex-col">
      <div role="tablist" aria-label="Round views" className="flex shrink-0 gap-1 overflow-x-auto border-b border-line px-3 [scrollbar-width:none] sm:px-5">
        {tabs.map(([t, label]) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={shown === t}
            onClick={() => setTab(t)}
            className={clsx("flex min-h-10 shrink-0 items-center border-b-2 px-3 text-[13px]", shown === t ? "border-accent text-fg" : "border-transparent text-subtle hover:text-fg")}
          >
            {label}
          </button>
        ))}
      </div>
      {shown === "round" && (
        <div className="mx-auto w-full max-w-4xl p-4 sm:p-6">
          <ReviewRounds projectId={projectId} taskId={task.id} only={round} onOpenChanges={onOpenChanges} onOpenDocument={() => {}} />
        </div>
      )}
      {shown === "code" && (
        <CodeAt
          projectId={projectId}
          task={task}
          entry={entry}
          onOpenChanges={onOpenChanges}
          fallback={<p className="p-4 text-subtle sm:p-6">The code of then wasn't kept: this is older than snapshots.</p>}
        />
      )}
      {shown === "conversation" && session && <ConversationAt projectId={projectId} sessionId={session} until={entry.at} />}
    </div>
  );
}

/** An agent's conversation as it was at `until`. */
function ConversationAt({ projectId, sessionId, until }: { projectId: string; sessionId: string; until: number }) {
  return (
    <section aria-label="The conversation then" className="flex min-h-[24rem] flex-1 flex-col">
      <div className="flex items-center gap-2 border-b border-line px-4 py-2 text-[12.5px] text-muted sm:px-6">
        <span>Up to then</span>
        <Link
          to="/p/$projectId/sessions/$sessionId"
          params={{ projectId, sessionId }}
          className="ml-auto text-[12.5px] text-accent hover:underline"
        >
          Open the agent's session
        </Link>
      </div>
      <ChatView sessionId={sessionId} live={false} until={until} className="min-h-0 flex-1" />
    </section>
  );
}
