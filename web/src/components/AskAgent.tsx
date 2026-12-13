import { useEffect, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { LoaderCircle, MessageCircleQuestion } from "lucide-react";

import type { AgentSession } from "../api";
import { languageName } from "../highlight";
import { rangeLabel, type LineRange } from "../lineSelection";
import { harnessAndModel } from "../models";
import { chatQuery, sessionQuery, sessionsQuery, useSendPrompt, useStartSession } from "../queries";
import { AttachButton, AttachmentList, useAttachments } from "./Attachments";
import { ChatItemView } from "./ChatView";
import { asksPermission, PermissionButtons } from "./PermissionButtons";
import { Button, ErrorText, Select, Textarea } from "./ui";
import { harnessName, harnessOf, useHarnesses } from "../harness";


/** The question as a prompt: where the lines are, the code itself, then the question. */
export function questionPrompt(path: string, range: LineRange, code: string, question: string) {
  const where = range.side === "old" ? `${rangeLabel(range)} as they were before the change` : rangeLabel(range);
  const fence = code.includes("```") ? "````" : "```";

  return `Question about ${path}, ${where}:\n\n${fence}${languageName(path) ?? ""}\n${code}\n${fence}\n\n${question.trim()}`;
}

/**
 * Asks an agent about some lines of code: a running session of the worktree
 * (or the project), or a new session started with the question.
 */
export function AskAgent({
  projectId,
  worktreeId,
  path,
  range,
  code,
  onClose,
}: {
  projectId: string;
  worktreeId: string;
  path: string;
  range: LineRange;
  code: string;
  onClose: () => void;
}) {
  const sessions = useQuery(sessionsQuery(projectId));
  const harnesses = useHarnesses(projectId);
  const send = useSendPrompt();
  const start = useStartSession(projectId);
  const [question, setQuestion] = useState("");
  const [target, setTarget] = useState("");
  const qc = useQueryClient();
  /** The session asked, and where its conversation stood before the question. */
  const [asked, setAsked] = useState<{ id: string; from: number } | null>(null);
  const files = useAttachments(projectId);

  const running = (sessions.data?.sessions ?? []).filter((s) => s.state !== "exited");

  const sessionsHere: AgentSession[] = [
    ...running.filter((s) => s.worktree_id === worktreeId),
    ...running.filter((s) => s.worktree_id !== worktreeId),
  ];

  const fresh = (harnesses.data ?? []).filter((h) => h.installed).map((h) => h.harness);
  const options = [...sessionsHere.map((s) => s.id), ...fresh.map((h) => `new:${h}`)];
  // Agents waiting for an answer can't take a question.
  const open = options.filter((o) => sessionsHere.find((s) => s.id === o)?.state !== "waiting");
  const chosen = open.includes(target) ? target : (open[0] ?? "");
  const chosenSession = sessionsHere.find((s) => s.id === chosen);
  const busy = send.isPending || start.isPending || files.blocked;

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (!question.trim() || !chosen || files.blocked) return;
    const text = questionPrompt(path, range, code, question);
    const attachments = files.ids;

    const asking = (id: string, from: number) => {
      files.clear();
      setAsked({ id, from });
    };

    if (chosenSession) {
      const id = chosenSession.id;
      void qc
        .fetchQuery({ ...chatQuery(id), staleTime: 0 })
        .then((chat) => chat.items.length)
        .catch(() => 0)
        .then((from) => send.mutate({ id, text, attachments }, { onSuccess: () => asking(id, from) }));
    } else {
      const harness = harnessOf(chosen.slice("new:".length));
      start.mutate(
        {
          worktree_id: worktreeId,
          harness,
          prompt: text,
          title: `Question about ${path.slice(path.lastIndexOf("/") + 1)}`,
          attachments,
        },
        { onSuccess: (s) => asking(s.id, 0) },
      );
    }
  };

  if (asked) {
    return <Answer projectId={projectId} sessionId={asked.id} from={asked.from} question={question} onClose={onClose} />;
  }

  return (
    <form
      onSubmit={submit}
      aria-label="Ask an agent"
      className={clsx(
        "flex flex-col gap-2 rounded-lg border bg-surface px-3 py-2.5 font-sans",
        files.dragging ? "border-accent" : "border-[#5a3418]",
      )}
      {...files.dropProps}
    >
      <p className="flex items-center gap-1.5 text-[12px] text-muted">
        <MessageCircleQuestion size={14} className="text-accent" aria-hidden="true" />
        Ask an agent about {range.side === "old" ? "removed " : ""}
        {rangeLabel(range)}
      </p>
      <Textarea
        autoFocus
        rows={3}
        value={question}
        onChange={(e) => setQuestion(e.target.value)}
        onPaste={files.onPaste}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) submit(e);

          if (e.key === "Escape") onClose();
        }}
        placeholder="What does this do? Why is it written this way?"
        aria-label="Question"
      />
      <AttachmentList items={files.items} onRemove={files.remove} />
      <ErrorText error={send.error ?? start.error} />
      <div className="flex flex-wrap items-center justify-end gap-2">
        <AttachButton onFiles={files.add} disabled={files.full} className="-ml-1.5" />
        {options.length === 0 ? (
          <span className="mr-auto text-[12px] text-subtle">No agent is available.</span>
        ) : (
          <Select
            aria-label="Ask"
            value={chosen}
            onChange={(e) => setTarget(e.target.value)}
            className="!h-9 mr-auto max-w-72 text-[12.5px]"
          >
            {sessionsHere.map((s) => (
              <option key={s.id} value={s.id} disabled={s.state === "waiting"}>
                #{s.number} {s.title} ({s.state === "waiting" ? "needs you" : harnessAndModel(s)})
              </option>
            ))}
            {fresh.map((h) => (
              <option key={h} value={`new:${h}`}>
                New {harnessName(h)} session
              </option>
            ))}
          </Select>
        )}
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={!question.trim() || !chosen || busy}>
          Ask
        </Button>
      </div>
    </form>
  );
}

/**
 * The agent's answer, shown where the question was asked: its conversation
 * from the question on, followed live, with room for a follow-up.
 */
function Answer({
  projectId,
  sessionId,
  from,
  question,
  onClose,
}: {
  projectId: string;
  sessionId: string;
  /** Conversation items before the question, which are left out. */
  from: number;
  question: string;
  onClose: () => void;
}) {
  const session = useQuery(sessionQuery(sessionId)).data;
  const chat = useQuery(chatQuery(sessionId, undefined, true));
  const send = useSendPrompt();
  const [followUp, setFollowUp] = useState("");
  const files = useAttachments(projectId);

  // The first message after `from` is the question itself, shown on top.
  const after = (chat.data?.items ?? []).slice(from);
  const first = after.findIndex((i) => i.kind === "user");
  const items = first >= 0 ? after.slice(first + 1) : after;

  // Right after asking, the agent may not have reported that it started.
  const busy =
    session?.state === "working" || session?.state === "starting" || (session?.state === "idle" && items.length === 0);

  const ready = session?.state === "idle" && !busy;

  // Harnesses may write the last lines just after reporting the turn's end.
  const { refetch } = chat;
  useEffect(() => {
    if (busy) return;
    const timer = setTimeout(() => void refetch(), 1_500);

    return () => clearTimeout(timer);
  }, [busy, refetch]);

  const canSend = (followUp.trim() || files.ids.length > 0) && !files.blocked && ready;

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (!canSend) return;
    send.mutate(
      { id: sessionId, text: followUp.trim(), attachments: files.ids },
      {
        onSuccess: () => {
          setFollowUp("");
          files.clear();
        },
      },
    );
  };

  return (
    <section aria-label="Answer" className="flex flex-col gap-2 rounded-lg border border-line bg-surface px-3 py-2.5 font-sans text-[13px]">
      <div className="flex items-center gap-2 text-[12px] text-muted">
        <MessageCircleQuestion size={14} className="shrink-0 text-accent" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate" title={question}>
          {question.trim()}
        </span>
        {session && (
          <Link
            to="/p/$projectId/sessions/$sessionId"
            params={{ projectId, sessionId }}
            className="shrink-0 text-accent hover:underline"
          >
            Agent #{session.number} →
          </Link>
        )}
      </div>
      <div role="log" aria-label="Agent's answer" className="flex max-h-[28rem] flex-col gap-3 overflow-auto py-1">
        {items.map((item, i) => (
          <ChatItemView key={i} item={item} live={busy} />
        ))}
        {busy && (
          <p className="flex items-center gap-1.5 text-[12px] text-subtle">
            <LoaderCircle size={13} className="animate-spin" aria-hidden="true" />
            {items.length ? "Still working…" : "Thinking…"}
          </p>
        )}
      </div>
      {session && asksPermission(session) && (
        <div className="flex flex-wrap items-center gap-2 rounded-md bg-[#33230f] px-2.5 py-2 text-[12px] text-[#ffd58a]">
          <span className="min-w-0 flex-1 truncate">{session.activity}</span>
          <PermissionButtons session={session} compact />
        </div>
      )}
      {session?.state === "waiting" && !asksPermission(session) && (
        <p className="text-[12px] text-waiting">The agent is waiting for an answer in its terminal.</p>
      )}
      <ErrorText error={send.error ?? chat.error} />
      <AttachmentList items={files.items} onRemove={files.remove} />
      <form onSubmit={submit} className="flex items-end gap-2" {...files.dropProps}>
        <AttachButton onFiles={files.add} disabled={files.full} />
        <Textarea
          rows={1}
          value={followUp}
          onChange={(e) => setFollowUp(e.target.value)}
          onPaste={files.onPaste}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) submit(e);

            if (e.key === "Escape") onClose();
          }}
          placeholder={ready ? "Ask a follow-up…" : "You can follow up once the agent is done"}
          aria-label="Follow-up"
          className="min-h-9 flex-1"
        />
        <Button type="submit" disabled={!canSend || send.isPending}>
          Send
        </Button>
        <Button onClick={onClose}>Close</Button>
      </form>
    </section>
  );
}
