import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Play, Plus, Send, Sparkles, SquareArrowOutUpRight, SquareTerminal } from "lucide-react";

import type { AgentSession, AssistantSettings, Task } from "../api";
import { harnessName, preferredHarness, harnessOf, useHarnesses } from "../harness";
import { harnessAndModel } from "../models";
import {
  assistantQuery,
  sessionQuery,
  taskAssistantQuery,
  useMessageTaskAssistant,
  useNewTaskAssistantConversation,
  useResumeSession,
  useSaveAssistantSettings,
  useSendPrompt,
  useStartAssistant,
} from "../queries";
import { AgentWorking } from "./AgentWorking";
import { ChatQuestion } from "./AgentQuestion";
import { AttachButton, AttachmentList, useAttachments } from "./Attachments";
import { ChatView, type UserMessageView } from "./ChatView";
import { ModelPicker } from "./ModelPicker";
import { ModePicker, ModeSelect } from "./ModePicker";
import { PermissionButtons, asksPermission, asksQuestions } from "./PermissionButtons";
import { ProfilePicker } from "./ProfilePicker";
import { PreviewToggle, PromptField } from "./PromptField";
import { StatePill } from "./StateDot";
import { Button, ErrorText, Field, Select, Textarea } from "./ui";
import { UsageMeters } from "./UsageMeters";
import { startsAsChat } from "../modes";

/** What to ask, sent at once or (`fill`) put in the box to finish. */
type Suggestion = { text: string; fill?: boolean };

const ON_THE_BOARD: Suggestion[] = [
  { text: "What is being worked on right now?" },
  { text: "Which tasks wait for me?" },
  { text: "Create a task to add rate limiting to the API" },
  { text: "Add an AI review step before my review" },
  { text: "Build me a page that shows how many tasks are in each column" },
];

const ON_A_TASK: Suggestion[] = [
  { text: "Where are we?" },
  { text: "What changed since the last review?" },
  { text: "Why did the reviewer ask for changes?" },
  { text: "Please also ", fill: true },
  { text: "Note a follow-up task: ", fill: true },
];

/**
 * The user's own words for a prompt: their message without the line Stithy
 * puts on top.
 */
export const assistantMessage: UserMessageView = (text) => {
  const at = text.indexOf("The user writes:\n\n");

  if (text.startsWith("[Stithy] ") && at >= 0) {
    return { text: text.slice(at + "The user writes:\n\n".length) };
  }

  // An answer to its proposal, from the card: the user's words, without what Stithy wraps them in.
  const answer = /^The user answers your proposed (?:workflow change|automation “[^”]*”):\n\n([\s\S]*)\n\nRevise it \(propose_\w+ again\) or explain why not\.$/.exec(text);

  if (answer) return { text: answer[1] ?? "" };

  const saved = /^The user saved your proposed automation as “([^”]*)”/.exec(text);

  if (saved) return { text: `Stithy told the assistant you saved its automation “${saved[1]}”`, stithy: true };

  // What became of its proposal, which Stithy tells it: not the user's words.
  const outcome = /^The user (applied|added|discarded) your proposed/.exec(text);

  if (outcome) {
    const what = outcome[1] === "added" ? "you added its new workflow" : outcome[1] === "discarded" ? "you discarded its proposal" : "you applied its workflow change";

    return { text: `Stithy told the assistant ${what}`, stithy: true };
  }

  // A workflow review Stithy asked for (Health): its instructions are for the assistant, not to read.
  const review = /^Review the workflow “([^”]*)” of this project\./.exec(text);

  if (review) return { text: `Stithy: review the workflow “${review[1]}”, with what Health recorded`, stithy: true };

  return { text };
};

type Message = { text: string; attachments: string[] };

/** One conversation with the assistant: on the board, or (with a task) on that task. */
export type AssistantConversation = {
  session: AgentSession | null;
  /** The conversation's agent is alive. */
  running: boolean;
  /** Messages waiting for its turn to end. */
  queued: number;
  /** Not loaded yet: nothing can be sent. */
  loading: boolean;
  send: (message: Message, onSuccess?: () => void) => void;
  sending: boolean;
  /** Ends this conversation and starts a new one. */
  restart: () => void;
  restarting: boolean;
  /** Picks an ended conversation up again; none when it can't be. */
  resume: (() => void) | null;
  error: unknown;
  sendError: unknown;
};

/** The assistant's conversation on the board, or on `taskId`. */
export function useAssistantConversation(projectId: string, taskId?: string): AssistantConversation {
  const onTask = !!taskId;
  const board = useQuery({ ...assistantQuery(projectId), enabled: !onTask });
  const task = useQuery({ ...taskAssistantQuery(taskId ?? ""), enabled: onTask });
  const message = useMessageTaskAssistant(taskId ?? "");
  const fresh = useNewTaskAssistantConversation(taskId ?? "");
  const start = useStartAssistant(projectId);
  const prompt = useSendPrompt();
  const resume = useResumeSession();
  const session = (onTask ? task.data?.session : board.data?.session) ?? null;
  const running = !!session && session.state !== "exited";

  if (onTask) {
    return {
      session,
      running,
      queued: task.data?.queued ?? 0,
      loading: !task.data,
      // The server starts, resumes or queues as needed.
      send: (m, onSuccess) => message.mutate(m, { onSuccess }),
      sending: message.isPending,
      restart: () => fresh.mutate(),
      restarting: fresh.isPending,
      resume: null,
      error: task.error ?? fresh.error,
      sendError: message.error,
    };
  }

  return {
    session,
    running,
    queued: 0,
    loading: !board.data,
    send: (m, onSuccess) =>
      session && running ? prompt.mutate({ id: session.id, ...m }, { onSuccess }) : start.mutate(m, { onSuccess }),
    sending: prompt.isPending || start.isPending,
    restart: () => start.mutate({ text: null, attachments: [] }),
    restarting: start.isPending,
    resume: session && !running && session.harness_session_id ? () => resume.mutate(session.id) : null,
    error: board.error ?? resume.error,
    sendError: prompt.error ?? start.error,
  };
}

const iconButton = "flex size-8 items-center justify-center rounded-md text-muted hover:bg-surface-2 hover:text-fg disabled:opacity-50";

/** The buttons every assistant chat has: its terminal and a new conversation. */
export function AssistantActions({ projectId, chat }: { projectId: string; chat: AssistantConversation }) {
  const { session } = chat;

  return (
    <>
      {session && chat.running && (
        <Link
          to="/p/$projectId/sessions/$sessionId"
          params={{ projectId, sessionId: session.id }}
          search={session.chat ? {} : { view: "terminal" }}
          title={session.chat ? "The assistant's session" : "The assistant's terminal"}
          aria-label={session.chat ? "Assistant's session" : "Assistant's terminal"}
          className={iconButton}
        >
          {session.chat ? <SquareArrowOutUpRight size={15} aria-hidden="true" /> : <SquareTerminal size={15} aria-hidden="true" />}
        </Link>
      )}
      {session && (
        <button
          type="button"
          onClick={chat.restart}
          disabled={chat.restarting}
          title="Start a new conversation with the assistant"
          aria-label="New conversation"
          className={iconButton}
        >
          <Plus size={15} aria-hidden="true" />
        </button>
      )}
    </>
  );
}

/**
 * The assistant's chat: the conversation, what it asks, and the box to write
 * in. With a `task` it is that task's chat (with its own small header);
 * without, the board's, under the page's header.
 */
export function AssistantChat({
  projectId,
  task,
  chat: given,
  className,
}: {
  projectId: string;
  task?: Task;
  /** The conversation, when the caller already holds it (the board's page). */
  chat?: AssistantConversation;
  className?: string;
}) {
  const own = useAssistantConversation(projectId, task?.id);
  const chat = given ?? own;
  const { session, running } = chat;
  const [draft, setDraft] = useState<string | null>(null);
  const clearDraft = useCallback(() => setDraft(null), []);
  const promptId = `assistant-prompt-${task?.id ?? "board"}`;

  return (
    <section aria-label="Assistant" className={clsx("@container/session flex min-h-0 flex-col", className)}>
      {task && (
        <header className="flex min-h-11 shrink-0 items-center gap-2 border-b border-line px-3">
          <Sparkles size={15} className="shrink-0 text-accent" aria-hidden="true" />
          <h2 className="font-semibold">Assistant</h2>
          {session && <StatePill compact state={session.state} />}
          <span className="min-w-0 flex-1 truncate text-[12px] text-subtle">{session && running ? harnessAndModel(session) : ""}</span>
          <AssistantActions projectId={projectId} chat={chat} />
        </header>
      )}
      <ErrorText error={chat.error} />
      {session ? (
        <ChatView
          sessionId={session.id}
          live={session.state === "working" || session.state === "starting"}
          empty={session.state === "starting" ? "The assistant is starting…" : "No messages yet."}
          className="flex-1"
          userMessage={assistantMessage}
        />
      ) : (
        <Intro onTask={!!task} chat={chat} onFill={setDraft} />
      )}
      <div className={clsx("flex shrink-0 flex-col gap-2 border-t border-line px-3 py-3", !task && "sm:px-5")}>
        <AgentWorking session={session} who="The assistant" />
        {session && asksPermission(session) && <PermissionButtons session={session} />}
        {session && asksQuestions(session) && <ChatQuestion session={session} />}
        {session && !running && (
          <p className="flex flex-wrap items-center gap-2 text-[12px] text-subtle">
            {task
              ? "The assistant is parked; your next message picks the conversation up again."
              : "This conversation has ended; a message starts a new one."}
            {chat.resume && (
              <Button onClick={chat.resume}>
                <Play size={14} aria-hidden="true" /> Resume it
              </Button>
            )}
          </p>
        )}
        {chat.queued > 0 && (
          <p className="text-[12px] text-subtle" role="status">
            {chat.queued === 1 ? "1 message waits" : `${chat.queued} messages wait`} for the assistant to finish its turn.
          </p>
        )}
        <Composer projectId={projectId} id={promptId} chat={chat} draft={draft} onDraftTaken={clearDraft} />
      </div>
    </section>
  );
}

function Intro({ onTask, chat, onFill }: { onTask: boolean; chat: AssistantConversation; onFill: (text: string) => void }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 overflow-auto px-4 py-6 text-center">
      <Sparkles size={24} className="text-accent" aria-hidden="true" />
      <div className="max-w-md">
        <p className="font-semibold">{onTask ? "Talk to the assistant about this task" : "Ask about the board"}</p>
        <p className="mt-1 text-[12.5px] text-subtle">
          {onTask
            ? "It knows the task, its agents and their reviews. Ask where things stand, or tell it what to change: it passes your words on to the agents and presses the workflow's buttons for you. It starts with your first message."
            : "The assistant knows the tasks, their agents and the workflows. When you ask, it creates, moves and starts tasks, proposes workflow changes for you to apply, and has plugins built in your plugin collections for what Stithy doesn't do. What it does on its own is the workflow’s Assistant setting."}
        </p>
      </div>
      <ul className="flex max-w-lg flex-wrap justify-center gap-2" aria-label="Suggestions">
        {(onTask ? ON_A_TASK : ON_THE_BOARD).map((s) => (
          <li key={s.text}>
            <button
              type="button"
              disabled={chat.sending || chat.loading}
              onClick={() => (s.fill ? onFill(s.text) : chat.send({ text: s.text, attachments: [] }))}
              className="rounded-full border border-line-strong px-3 py-1.5 text-[12.5px] text-fg-2 hover:border-accent hover:text-fg disabled:opacity-50"
            >
              {s.fill ? `${s.text.trim()}…` : s.text}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

function Composer({
  projectId,
  id,
  chat,
  draft,
  onDraftTaken,
}: {
  projectId: string;
  id: string;
  chat: AssistantConversation;
  /** Text a suggestion put in the box. */
  draft: string | null;
  onDraftTaken: () => void;
}) {
  const [text, setText] = useState("");
  const [preview, setPreview] = useState(false);
  const files = useAttachments(projectId);
  useEffect(() => {
    if (draft === null) return;
    setText(draft);
    onDraftTaken();
    document.getElementById(id)?.focus();
  }, [draft, onDraftTaken, id]);
  const ready = (text.trim() || files.ids.length > 0) && !files.blocked && !chat.sending && !chat.loading;
  // Sent before the conversation had loaded: it goes once it has, rather than being dropped.
  const [waiting, setWaiting] = useState(false);

  const send = () =>
    chat.send({ text, attachments: files.ids }, () => {
      setText("");
      setPreview(false);
      files.clear();
    });

  const submit = (e: FormEvent) => {
    e.preventDefault();

    if (chat.loading && (text.trim() || files.ids.length > 0)) setWaiting(true);

    if (!ready) return;
    send();
  };

  useEffect(() => {
    if (!waiting || chat.loading) return;
    setWaiting(false);

    if ((text.trim() || files.ids.length > 0) && !files.blocked && !chat.sending) send();
    // Only when loading ends; send uses the text as it is then.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [waiting, chat.loading]);

  return (
    <form onSubmit={submit} className="flex flex-col gap-2" {...files.dropProps}>
      <ErrorText error={chat.sendError} />
      <div
        className={clsx(
          "flex flex-col rounded-xl border bg-surface p-1.5 focus-within:border-accent focus-within:shadow-[0_0_0_3px_#ff7a2f33]",
          files.dragging ? "border-accent" : "border-line-strong",
        )}
      >
        <AttachmentList items={files.items} onRemove={files.remove} className="px-1 pt-0.5 pb-2" />
        <div className="flex items-end gap-2">
          <AttachButton onFiles={files.add} disabled={files.full} />
          <label htmlFor={id} className="sr-only">
            Message to the assistant
          </label>
          <PromptField id={id} value={text} onChange={setText} onPaste={files.onPaste} placeholder="Ask the assistant…" preview={preview} />
          <PreviewToggle on={preview} onToggle={() => setPreview((v) => !v)} disabled={!preview && !text.trim()} />
          <Button type="submit" variant="primary" aria-label="Send" disabled={!ready} className="size-9 rounded-lg! px-0 max-sm:size-11">
            <Send size={16} aria-hidden="true" />
          </Button>
        </div>
        {chat.session && chat.running && <SessionControls sessionId={chat.session.id} />}
      </div>
    </form>
  );
}

/** The running conversation's mode and how much of its context and the plan's limits it uses, as a session's own prompt has them. */
function SessionControls({ sessionId }: { sessionId: string }) {
  const detail = useQuery(sessionQuery(sessionId));

  if (!detail.data?.can_type) return null;

  return (
    <div className="flex items-center gap-3 px-0.5 pt-1">
      <ModePicker session={detail.data} />
      <UsageMeters usage={detail.data.usage} spent={detail.data.spent} />
    </div>
  );
}

/** How the project's assistant runs, on the board and on every task: its agent and what it is told. */
export function AssistantSettingsForm({ projectId, canEdit }: { projectId: string; canEdit: boolean }) {
  const view = useQuery(assistantQuery(projectId));
  const harnesses = useHarnesses(projectId);
  const save = useSaveAssistantSettings(projectId);
  const saved = view.data?.settings;
  const [draft, setDraft] = useState<AssistantSettings | null>(null);
  const value = draft ?? saved;

  if (!value) return <ErrorText error={view.error} />;
  const set = (patch: Partial<AssistantSettings>) => setDraft({ ...value, ...patch });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate({ ...value, instructions: value.instructions.trim() }, { onSuccess: () => setDraft(null) });
  };

  return (
    <form aria-label="Assistant" onSubmit={submit} className="flex flex-col gap-4 rounded-xl border border-line bg-surface p-4">
      <p className="text-subtle">
        One assistant answers on the board and in every task's chat, when you write to it. Changes apply to the next
        conversation.
      </p>
      <fieldset disabled={!canEdit} className="flex flex-col gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <Field label="Harness" htmlFor="as-harness">
            <Select
              id="as-harness"
              value={value.harness}
              onChange={(e) => set({ harness: harnessOf(e.target.value), model: null, profile: null, mode: null })}
            >
              {(harnesses.data ?? [{ harness: preferredHarness(), installed: true, version: null, path: null }]).map((h) => (
                <option key={h.harness} value={h.harness} disabled={!h.installed}>
                  {harnessName(h.harness)}
                  {h.installed ? "" : " (not installed)"}
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Model" htmlFor="as-model" hint="Star models to keep them at the top.">
            <ModelPicker id="as-model" harness={value.harness} value={value.model ?? ""} onChange={(m) => set({ model: m || null })} />
          </Field>
          <Field label="Profile" htmlFor="as-profile">
            <ProfilePicker
              id="as-profile"
              by="name"
              harness={value.harness}
              value={value.profile ?? ""}
              onChange={(name) => set({ profile: name || null })}
            />
          </Field>
          <Field label="Mode" htmlFor="as-mode">
            <ModeSelect id="as-mode" harness={value.harness} chat={startsAsChat(value.harness, false)} value={value.mode ?? ""} onChange={(m) => set({ mode: m || null })} />
          </Field>
        </div>
        <Field
          label="Instructions"
          htmlFor="as-instructions"
          hint="Added to what the assistant is told, e.g. how this project names and labels tasks."
        >
          <Textarea
            id="as-instructions"
            rows={4}
            value={value.instructions}
            onChange={(e) => set({ instructions: e.target.value })}
            placeholder="Write task titles as imperatives. Label bugs with type::bug."
          />
        </Field>
      </fieldset>
      <ErrorText error={save.error} />
      {canEdit && (
        <div className="flex justify-end gap-2">
          {draft && <Button onClick={() => setDraft(null)}>Discard</Button>}
          <Button type="submit" variant="primary" disabled={!draft || save.isPending}>
            Save
          </Button>
        </div>
      )}
    </form>
  );
}
