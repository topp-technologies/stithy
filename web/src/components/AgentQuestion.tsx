import { useEffect, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Bot, Check, ChevronLeft, ChevronRight } from "lucide-react";

import type { AgentSession, Question, Task, TaskQuestion } from "../api";
import { chatQuery, sessionsQuery, useAnswerChatQuestions, useAnswerQuestion } from "../queries";
import { Markdown } from "./Markdown";
import { Button, ErrorText, Input, Textarea } from "./ui";
import { json, texts } from "../parse";

/** Who asks: the assistant, or one of the task's agents. */
function useAsker(projectId: string, q: TaskQuestion): string {
  const sessions = useQuery(sessionsQuery(projectId));
  const s = sessions.data?.sessions.find((x) => x.id === q.session_id);

  if (!s) return "An agent asks";

  if (s.role === "assistant") return "The assistant asks";

  return `Agent #${s.number}${s.role ? ` (${s.role})` : ""} asks`;
}

/**
 * What one of the task's agents asks, until answered: one to four questions,
 * each with a box for the answer, or numbered options (maybe one recommended,
 * maybe several to pick) with the user's own words as the last choice.
 */
export function AgentQuestion({ projectId, task }: { projectId: string; task: Task }) {
  const q = task.question;

  if (!q) return null;

  const asked = `${q.session_id}:${q.questions.map((x) => x.question).join("|")}`;

  return <TaskQuestionCard key={asked} asked={asked} projectId={projectId} taskId={task.id} q={q} />;
}

function TaskQuestionCard({ projectId, taskId, asked, q }: { projectId: string; taskId: string; asked: string; q: TaskQuestion }) {
  const asker = useAsker(projectId, q);
  const answer = useAnswerQuestion(taskId);

  return <QuestionCard asker={asker} laterKey={`${taskId}/${asked}`} idBase={taskId} questions={q.questions} answer={answer} />;
}

/**
 * What a chat's agent asks with its own question tool (Claude Code's
 * AskUserQuestion), outside a task: it waits on the answers.
 */
export function ChatQuestion({ session }: { session: AgentSession }) {
  const chat = useQuery(chatQuery(session.id, undefined, true));
  const answer = useAnswerChatQuestions(session.id);
  const questions = chat.data?.permission?.questions ?? [];

  if (!questions.length) return null;
  const asked = `${session.id}/${questions.map((x) => x.question).join("|")}`;

  return <QuestionCard key={asked} asker={`Agent #${session.number} asks`} laterKey={asked} idBase={session.id} questions={questions} answer={answer} />;
}

/** Sends the answers: one per question, none to dismiss. */
interface Answering {
  mutate: (answer: { answers: { options: number[]; text?: string }[] }) => void;
  reset: () => void;
  isPending: boolean;
  error: Error | null;
}

/** Questions the user put aside for later (in this browser), until they're answered. */
const LATER = "stithy.questions-later";

function laterSet(): string[] {
  try {
    return texts(json(localStorage.getItem(LATER) ?? "[]"));
  } catch {
    return [];
  }
}

function useLater(id: string): [boolean, (later: boolean) => void] {
  const [later, setLater] = useState(() => laterSet().includes(id));

  const change = (on: boolean) => {
    setLater(on);

    try {
      // Only the last few: answered ones drop out.
      const rest = laterSet().filter((x) => x !== id);
      localStorage.setItem(LATER, JSON.stringify(on ? [...rest, id].slice(-50) : rest));
    } catch {
      // Not kept; it shows again next time.
    }
  };

  return [later, change];
}

/** What the user has chosen for one question so far. */
interface Draft {
  picked: number[];
  /** Their own words: the last choice, or (picking several) added to the picks. */
  own: boolean;
  text: string;
}

const fresh = (q: Question): Draft => ({ picked: q.recommended != null ? [q.recommended] : [], own: false, text: "" });

const answered = (q: Question, d: Draft) => (q.options.length === 0 || d.own ? !!d.text.trim() : d.picked.length > 0);

function QuestionCard({ asker, laterKey, idBase, questions, answer }: { asker: string; laterKey: string; idBase: string; questions: Question[]; answer: Answering }) {
  const q = { questions };
  const [later, setLater] = useLater(laterKey);
  const [drafts, setDrafts] = useState<Draft[]>(() => questions.map(fresh));
  useEffect(() => answer.reset(), [laterKey]); // eslint-disable-line react-hooks/exhaustive-deps
  const set = (i: number, d: Draft) => setDrafts((all) => all.map((x, j) => (j === i ? d : x)));
  // Several questions: one at a time, the user steps through them.
  const [page, setPage] = useState(0);

  const draft = (i: number) => drafts[i] ?? fresh(q.questions[i]!);
  const total = q.questions.length;
  const current = Math.min(page, total - 1);
  const last = current === total - 1;
  // A question left without a pick is skipped; at least one answered.
  const any = q.questions.some((x, i) => answered(x, draft(i)));

  const send = (e: FormEvent) => {
    e.preventDefault();

    if (!last) {
      setPage(current + 1);

      return;
    }

    if (!any) return;
    answer.mutate({
      answers: q.questions.map((x, i) => {
        const d = draft(i);

        if (!answered(x, d)) return { options: [] };
        const text = d.text.trim() || undefined;

        if (x.options.length === 0) return { options: [], text };

        return { options: x.multi_select || !d.own ? d.picked : [], text: d.own ? text : undefined };
      }),
    });
  };

  const several = q.questions.length > 1;

  if (later) {
    // Put aside: one line, the answers so far kept while the page is open.
    return (
      <section aria-label={asker} className="mx-3 mt-3 flex items-center gap-2 rounded-xl border border-waiting/40 bg-waiting-soft/40 py-1.5 pr-1.5 pl-3 sm:mx-5">
        <Bot size={14} className="shrink-0 text-waiting" aria-hidden="true" />
        <p className="min-w-0 flex-1 truncate text-[13px] text-fg-2">
          <span className="text-waiting">{asker}</span>
          {several ? ` ${total} questions: ` : ": "}
          {q.questions[0]?.question}
        </p>
        <Button onClick={() => setLater(false)}>{several ? "Show questions" : "Show question"}</Button>
      </section>
    );
  }

  return (
    <section aria-label={asker} className="mx-3 mt-3 rounded-xl border border-waiting/40 bg-waiting-soft/40 p-3 sm:mx-5 sm:p-4">
      <div className="mb-1 flex items-center gap-2">
        <h2 className="flex flex-1 items-center gap-2 text-[12px] font-medium text-waiting">
          <Bot size={14} aria-hidden="true" /> {asker}
        </h2>
        {several && (
          <nav aria-label="Questions" className="flex items-center gap-1 text-[12px] text-muted">
            <button
              type="button"
              aria-label="Previous question"
              disabled={current === 0}
              onClick={() => setPage(current - 1)}
              className="grid size-7 place-items-center rounded-md hover:bg-panel disabled:opacity-30"
            >
              <ChevronLeft size={15} aria-hidden="true" />
            </button>
            <span aria-live="polite" className="min-w-8 text-center font-mono tabular-nums">
              {current + 1}/{total}
            </span>
            <button
              type="button"
              aria-label="Next question"
              disabled={current === total - 1}
              onClick={() => setPage(current + 1)}
              className="grid size-7 place-items-center rounded-md hover:bg-panel disabled:opacity-30"
            >
              <ChevronRight size={15} aria-hidden="true" />
            </button>
          </nav>
        )}
      </div>
      <form onSubmit={send} className="flex flex-col gap-2">
        {q.questions.map((x, i) => (
          <div key={x.question} hidden={i !== current}>
            <OneQuestion idBase={idBase} index={i} several={several} q={x} draft={draft(i)} onChange={(d) => set(i, d)} onSubmit={send} />
          </div>
        ))}
        <ErrorText error={answer.error} />
        <div className="flex justify-end gap-2">
          <Button onClick={() => setLater(true)} title="Put it aside; it stays open" className="mr-auto">
            Later
          </Button>
          <Button onClick={() => answer.mutate({ answers: [] })} disabled={answer.isPending} title={several ? "Close the questions without answers" : "Close the question without an answer"}>
            Dismiss
          </Button>
          {last ? (
            <Button type="submit" variant="primary" disabled={!any || answer.isPending} title={several ? "Questions left without a pick are skipped" : undefined}>
              Answer
            </Button>
          ) : (
            <Button type="submit" variant="primary">
              Next
            </Button>
          )}
        </div>
      </form>
    </section>
  );
}

function OneQuestion({
  idBase,
  index,
  several,
  q,
  draft,
  onChange,
  onSubmit,
}: {
  idBase: string;
  index: number;
  several: boolean;
  q: Question;
  draft: Draft;
  onChange: (d: Draft) => void;
  onSubmit: (e: FormEvent) => void;
}) {
  const own = q.options.length; // the "own words" choice comes after the options
  const name = `answer-${idBase}-${index}`;

  const toggle = (i: number) => {
    if (q.multi_select) {
      onChange({ ...draft, picked: draft.picked.includes(i) ? draft.picked.filter((x) => x !== i) : [...draft.picked, i].sort() });
    } else {
      onChange({ ...draft, picked: [i], own: false });
    }
  };

  // A radio picked again is let go: nothing picked skips the question.
  const unpick = (i: number) => {
    if (!q.multi_select && !draft.own && draft.picked.includes(i)) onChange({ ...draft, picked: [] });
  };

  const label = several ? `Answers to “${q.question}”` : "Answers";

  return (
    <div role="group" aria-label={q.question}>
      <p className="flex flex-wrap items-baseline gap-2 font-medium text-fg">
        {q.header && <span className="rounded-full border border-line-strong px-1.5 text-[11px] font-normal text-muted">{q.header}</span>}
        {q.question}
        {q.multi_select && <span className="text-[12px] font-normal text-subtle">Pick any</span>}
      </p>
      {q.description && (
        <div className="mt-1 text-[13px] text-muted">
          <Markdown>{q.description}</Markdown>
        </div>
      )}
      <div className="mt-2">
        {q.options.length === 0 ? (
          <Textarea
            aria-label={several ? `Your answer to “${q.question}”` : "Your answer"}
            rows={2}
            value={draft.text}
            onChange={(e) => onChange({ ...draft, text: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) onSubmit(e);
            }}
            placeholder="Your answer"
          />
        ) : (
          <ol role={q.multi_select ? "group" : "radiogroup"} aria-label={label} className="flex flex-col gap-1.5">
            {q.options.map((o, i) => {
              const on = draft.picked.includes(i) && (q.multi_select || !draft.own);

              return (
                <li key={o.label}>
                  <label
                    className={clsx(
                      "flex cursor-pointer gap-2.5 rounded-lg border px-3 py-2",
                      on ? "border-accent bg-accent-soft/30" : "border-line-strong bg-panel/60 hover:border-[#3a332a]",
                    )}
                  >
                    <input
                      type={q.multi_select ? "checkbox" : "radio"}
                      name={name}
                      checked={on}
                      onChange={() => toggle(i)}
                      onClick={() => unpick(i)}
                      className="sr-only"
                      aria-label={o.label}
                    />
                    <span className="flex w-4 shrink-0 justify-center font-mono text-[12px] leading-5 text-subtle">
                      {q.multi_select && on ? <Check size={13} className="mt-1 text-accent" aria-hidden="true" /> : `${i + 1}.`}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="text-fg">{o.label}</span>
                      {q.recommended === i && <span className="ml-2 text-[12px] text-done">(recommended)</span>}
                      {o.description && <span className="block text-[12px] text-subtle">{o.description}</span>}
                    </span>
                  </label>
                </li>
              );
            })}
            <li>
              <label
                className={clsx(
                  "flex items-center gap-2.5 rounded-lg border px-3 py-1",
                  draft.own ? "border-accent bg-accent-soft/30" : "border-line-strong bg-panel/60",
                )}
              >
                <input
                  type={q.multi_select ? "checkbox" : "radio"}
                  name={name}
                  checked={draft.own}
                  onChange={() => onChange({ ...draft, own: q.multi_select ? !draft.own : true })}
                  onClick={() => {
                    if (!q.multi_select && draft.own) onChange({ ...draft, own: false, picked: [] });
                  }}
                  className="sr-only"
                  aria-label="Something else"
                />
                <span className="w-4 shrink-0 font-mono text-[12px] text-subtle">{own + 1}.</span>
                <Input
                  aria-label={several ? `Your answer to “${q.question}”` : "Your answer"}
                  value={draft.text}
                  onFocus={() => onChange({ ...draft, own: true })}
                  onChange={(e) => onChange({ ...draft, text: e.target.value, own: true })}
                  placeholder={q.multi_select ? "Something else, or a note…" : "Something else…"}
                  className="!h-9 flex-1 !border-0 !bg-transparent !px-0"
                />
              </label>
            </li>
          </ol>
        )}
      </div>
    </div>
  );
}
