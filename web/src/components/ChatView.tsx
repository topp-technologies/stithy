import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import {
  AlertTriangle,
  Bot,
  Brain,
  ChevronRight,
  Circle,
  Bell,
  CircleCheck,
  CircleDot,
  FileText,
  FilePen,
  FilePlus,
  Globe,
  Image as ImageIcon,
  ListTodo,
  LoaderCircle,
  Plug,
  Search,
  Sparkles,
  SquareTerminal,
  Wrench,
} from "lucide-react";

import type { ChatItem } from "../api";
import { highlight, highlightLines } from "../highlight";
import { chatQuery } from "../queries";
import { Markdown } from "./Markdown";
import { ErrorText } from "./ui";
import { bool, fields, list, num, type Raw, text } from "../parse";

/**
 * A session's (or sub-agent's) conversation, read from the harness's
 * transcript and rendered in the browser. Follows new messages while
 * scrolled to the bottom.
 */
export function ChatView({
  sessionId,
  agent,
  live,
  onOpenSubagent,
  empty,
  className,
  userMessage,
  until,
}: {
  sessionId: string;
  agent?: string;
  /** Poll while the agent works. */
  live: boolean;
  onOpenSubagent?: (agentId: string) => void;
  empty?: string;
  className?: string;
  /** How a prompt shows: the user's own words, or a note from Stithy. */
  userMessage?: UserMessageView;
  /** Only what was said up to then (unix seconds): the conversation as it was. */
  until?: number;
}) {
  const chat = useQuery(chatQuery(sessionId, agent, live));
  const scroller = useRef<HTMLDivElement>(null);
  const atBottom = useRef(true);
  // The height scroll events were last judged at: one the view's own resize causes doesn't count as reading back.
  const judgedAt = useRef(0);
  const all = chat.data?.items;
  const items = useMemo(() => upTo(all ?? [], until), [all, until]);

  useLayoutEffect(() => {
    const el = scroller.current;

    if (el && atBottom.current) el.scrollTop = el.scrollHeight;
  }, [items.length, chat.dataUpdatedAt]);

  // Harnesses may write the last lines just after reporting the turn's end.
  const { refetch } = chat;
  useEffect(() => {
    if (live) return;
    const timers = [1_000, 3_000].map((ms) => setTimeout(() => void refetch(), ms));

    return () => timers.forEach(clearTimeout);
  }, [live, refetch]);

  // Stay at the newest message when the view gets smaller (the on-screen
  // keyboard opens) or what it shows grows (a picture loads).
  useEffect(() => {
    const el = scroller.current;

    if (!el) return;

    const observer = new ResizeObserver(() => {
      judgedAt.current = el.clientHeight;

      if (atBottom.current) el.scrollTop = el.scrollHeight;
    });

    observer.observe(el);

    if (el.firstElementChild) observer.observe(el.firstElementChild);

    return () => observer.disconnect();
  }, []);

  // Start at the newest message when switching conversations.
  useEffect(() => {
    atBottom.current = true;
  }, [sessionId, agent]);

  return (
    <div
      ref={scroller}
      onScroll={(e) => {
        const el = e.currentTarget;

        // Scrolled by its own resize, before the observer followed it: still where the reader was.
        if (el.clientHeight !== judgedAt.current) {
          judgedAt.current = el.clientHeight;

          if (atBottom.current) el.scrollTop = el.scrollHeight;

          return;
        }

        atBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
      }}
      className={clsx("min-h-0 overflow-auto", className)}
      role="log"
      aria-label={agent ? "Sub-agent conversation" : "Conversation"}
    >
      <div className="mx-auto flex max-w-3xl flex-col gap-3 px-3 py-4 sm:px-5">
        <ErrorText error={chat.error} />
        {chat.isLoading && <p className="text-subtle">Loading conversation…</p>}
        {chat.data && items.length === 0 && (
          <p className="py-8 text-center text-subtle">{empty ?? "No messages yet."}</p>
        )}
        {items.map((item, i) => (
          <ChatItemView
            key={i}
            item={item}
            live={live}
            onOpenSubagent={onOpenSubagent}
            sessionId={agent ? undefined : sessionId}
            userMessage={userMessage}
          />
        ))}
      </div>
    </div>
  );
}

/** A prompt as the chat shows it: the user's words, or (`stithy`) a note Stithy sent. */
/** Stithy lists a prompt's attachments below it as "Attached files:" and a path per line. */
interface Attached {
  body: string;
  files: string[];
}

function attachedFiles(text: string): Attached {
  const m = /(?:^|\n\n)Attached files:\n((?:- .+(?:\n|$))+)$/.exec(text);

  if (!m) return { body: text, files: [] };
  const files = (m[1] ?? "").split("\n").filter(Boolean).map((l) => l.slice(2));

  return { body: text.slice(0, m.index), files };
}

/** The file's name as uploaded: without the folder and the id Stithy puts before it. */
const attachmentName = (path: string) => (path.split("/").pop() ?? path).replace(/^[0-9a-f]{8}-/, "");

export type UserMessageView = (text: string) => { text: string; stithy?: boolean };

/** One message, tool call or note of a conversation. */
export const ChatItemView = memo(function ChatItemView({
  item,
  live,
  onOpenSubagent,
  sessionId,
  userMessage,
}: {
  item: ChatItem;
  live: boolean;
  onOpenSubagent?: (agentId: string) => void;
  /** The conversation's session, for showing its images. */
  sessionId?: string;
  userMessage?: UserMessageView;
}) {
  switch (item.kind) {
    case "user": {
      const shown = item.text && userMessage ? userMessage(item.text) : { text: item.text };

      if (shown.stithy) {
        return (
          <details className="group text-[12px] text-subtle">
            <summary className="flex cursor-pointer list-none items-center gap-1.5 hover:text-muted">
              <ChevronRight size={13} className="transition group-open:rotate-90" aria-hidden="true" />
              <Bell size={13} aria-hidden="true" /> {shown.text.split("\n").find((l) => l.trim()) ?? "From Stithy"}
            </summary>
            <Markdown className="mt-1 ml-5 [&_p]:whitespace-pre-wrap">{item.text ?? ""}</Markdown>
          </details>
        );
      }

      const { body, files } = attachedFiles(shown.text ?? "");

      return (
        <div className="ml-auto flex max-w-[85%] flex-col items-end gap-1.5">
          {item.images && item.images.length > 0 && (
            <div className="flex flex-wrap justify-end gap-1.5">
              {item.images.map((img) =>
                sessionId ? (
                  <a
                    key={`${img.entry}/${img.index}`}
                    href={`/api/sessions/${sessionId}/chat/images/${encodeURIComponent(img.entry)}/${img.index}`}
                    target="_blank"
                    rel="noreferrer"
                    className="overflow-hidden rounded-xl border border-line-strong"
                  >
                    <img
                      src={`/api/sessions/${sessionId}/chat/images/${encodeURIComponent(img.entry)}/${img.index}`}
                      alt={`Image ${img.index + 1}`}
                      loading="lazy"
                      className="max-h-48 max-w-full object-contain"
                    />
                  </a>
                ) : (
                  <span key={`${img.entry}/${img.index}`} className="flex items-center gap-1 rounded-lg bg-accent-soft px-2.5 py-1 text-[12px] text-fg-2">
                    <ImageIcon size={13} aria-hidden="true" /> Image
                  </span>
                ),
              )}
            </div>
          )}
          {body && (
            <div className="max-w-full min-w-0 rounded-2xl rounded-br-md bg-accent-soft px-3.5 py-2 text-fg [overflow-wrap:anywhere]">
              <Markdown className="[&_p]:whitespace-pre-wrap">{body}</Markdown>
            </div>
          )}
          {files.length > 0 && (
            <ul aria-label="Attached files" className="flex flex-wrap justify-end gap-1.5">
              {files.map((path) => (
                <li key={path} title={path} className="flex max-w-full min-w-0 items-center gap-1 rounded-lg bg-accent-soft px-2.5 py-1 text-[12px] text-fg-2">
                  <FileText size={13} className="shrink-0" aria-hidden="true" />
                  <span className="truncate">{attachmentName(path)}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      );
    }

    case "assistant":
      // An agent's single line breaks are lines, as in its terminal (a list of numbers, one per line).
      return <Markdown className="text-fg-2 [&_p]:whitespace-pre-line">{item.text}</Markdown>;
    case "thinking":
      return (
        <details className="group text-[12px] text-subtle">
          <summary className="flex cursor-pointer list-none items-center gap-1.5 hover:text-muted">
            <ChevronRight size={13} className="transition group-open:rotate-90" aria-hidden="true" />
            <Brain size={13} aria-hidden="true" /> Thinking
          </summary>
          <p className="mt-1 ml-5 whitespace-pre-wrap">{item.text}</p>
        </details>
      );
    case "notice":
      return (
        <p
          className={clsx(
            "flex items-start justify-center gap-1.5 text-center text-[12px] whitespace-pre-wrap",
            item.error ? "text-[#f2a7a7]" : "text-subtle",
          )}
        >
          {item.error && <AlertTriangle size={13} className="mt-0.5 shrink-0" aria-hidden="true" />}
          {item.text}
        </p>
      );
    case "tool": {
      const command = shellCommand(item);

      if (command) return <CommandItem item={item} command={command} live={live} />;
      const file = fileAccess(item);

      if (file) return <FileItem item={item} file={file} live={live} />;

      return <ToolItem item={item} live={live} onOpenSubagent={onOpenSubagent} />;
    }
  }
});

type ToolCall = Extract<ChatItem, { kind: "tool" }>;

/** A shell command run by the agent: Claude Code's `Bash`, pi's `bash`. */
function shellCommand(item: ToolCall) {
  if (item.name !== "Bash" && item.name !== "bash") return null;
  const input = fields(item.input);
  const command = text(input?.command);

  if (command === undefined) return null;

  return {
    command: command.trim(),
    description: text(input?.description) ?? null,
    background: input?.run_in_background === true,
  };
}

/**
 * A command as in a terminal: what it is for, the highlighted command after
 * a `$`, and its output when opened.
 */
function CommandItem({ item, command, live }: { item: ToolCall; command: NonNullable<ReturnType<typeof shellCommand>>; live: boolean }) {
  const running = item.output === null && live;
  const html = useHighlightedHtml(command.command, "command.sh");
  const code = "min-w-0 font-mono text-[12px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]";

  return (
    <details className="group rounded-lg border border-line bg-surface text-[12px]" aria-label={`Command: ${command.description ?? command.command}`}>
      <summary className="flex cursor-pointer list-none flex-col gap-1 px-2.5 py-2 hover:bg-surface-2">
        <span className="flex items-center gap-2">
          <ChevronRight size={13} className="shrink-0 text-subtle transition group-open:rotate-90" aria-hidden="true" />
          <SquareTerminal size={14} className="shrink-0 text-subtle" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate font-medium text-fg-2">{command.description ?? "Command"}</span>
          {command.background && <span className="shrink-0 rounded bg-surface-2 px-1.5 text-subtle">background</span>}
          {running && <LoaderCircle size={13} className="shrink-0 animate-spin text-working" aria-label="running" />}
          {item.is_error && <span className="shrink-0 text-[#f2a7a7]">failed</span>}
        </span>
        <span className="flex gap-2 rounded-md bg-[#0d0c0a] px-2.5 py-1.5">
          <span className="shrink-0 font-mono text-[12px] leading-relaxed text-accent select-none" aria-hidden="true">
            $
          </span>
          {/* Folded: the first few lines; open: all of it. */}
          {html === null ? (
            <code className={clsx(code, "text-fg-2 line-clamp-3 group-open:line-clamp-none")}>{command.command}</code>
          ) : (
            <code
              className={clsx(code, "text-fg-2 line-clamp-3 group-open:line-clamp-none")}
              dangerouslySetInnerHTML={{ __html: html }}
            />
          )}
        </span>
      </summary>
      <div className="border-t border-line px-2.5 py-2">
        {item.output === null ? (
          <p className="text-subtle">{running ? "Running…" : "No output."}</p>
        ) : (
          <pre
            className={clsx(
              "max-h-80 overflow-auto rounded-md bg-[#0d0c0a] p-2.5 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]",
              item.is_error ? "text-[#f2a7a7]" : "text-muted",
            )}
          >
            {item.output || "(no output)"}
          </pre>
        )}
      </div>
    </details>
  );
}

/** What a read, write or edit tool call did to a file (Claude Code's and pi's tools). */
type FileAccess =
  | { kind: "read"; path: string; offset: number | null; limit: number | null }
  | { kind: "write"; path: string; content: string }
  | { kind: "edit"; path: string; edits: { old: string; new: string }[] };

function fileAccess(item: ToolCall): FileAccess | null {
  const input = fields(item.input) ?? {};
  const str = (key: string) => text(input[key]) ?? null;
  const number = (key: string) => num(input[key]) ?? null;
  const path = str("file_path") ?? str("path");

  if (!path) return null;

  switch (item.name) {
    case "Read":
    case "read":
      return { kind: "read", path, offset: number("offset"), limit: number("limit") };
    case "Write":
    case "write": {
      const content = str("content");

      return content === null ? null : { kind: "write", path, content };
    }

    case "Edit":
    case "MultiEdit":
    case "edit": {
      // Claude: old_string/new_string, or MultiEdit's edits; pi: edits of oldText/newText.
      const pairs = list(input.edits)?.map(fields) ?? [input];

      const edits = pairs.flatMap((e) => {
        const old = text(e?.old_string ?? e?.oldText);
        const next = text(e?.new_string ?? e?.newText);

        return old !== undefined && next !== undefined ? [{ old, new: next }] : [];
      });

      return edits.length ? { kind: "edit", path, edits } : null;
    }
  }

  return null;
}

const lineCount = (text: string) => (text === "" ? 0 : text.replace(/\n$/, "").split("\n").length);

/**
 * Lines of a read result: Claude Code numbers them (`12\tcode`, older
 * versions `    12→code`); pi's come plain, starting at the requested line.
 */
function readLines(output: string, offset: number | null): { n: number; text: string }[] {
  const lines = output.replace(/\n$/, "").split("\n");
  const numbered = lines.map((l) => /^\s*(\d+)(?:\t|→)(.*)$/.exec(l));

  if (numbered.every(Boolean)) return numbered.map((m) => ({ n: Number(m![1]), text: m![2]! }));

  return lines.map((text, i) => ({ n: (offset ?? 1) + i, text }));
}

/** Highlighted HTML per line (null until loaded, or for unknown languages). */
function useHighlighted(code: string, path: string) {
  const [html, setHtml] = useState<string[] | null>(null);
  useEffect(() => {
    let current = true;
    setHtml(null);
    highlightLines(code, path).then(
      (h) => current && setHtml(h),
      () => {},
    );

    return () => {
      current = false;
    };
  }, [code, path]);

  return html;
}

type CodeLine = { n?: number; text: string; html?: string; mark?: "add" | "del" };

function CodeLines({ lines, label }: { lines: CodeLine[]; label: string }) {
  return (
    <div role="region" aria-label={label} className="max-h-80 overflow-auto rounded-md bg-[#0d0c0a] py-1.5 font-mono text-[11.5px] leading-relaxed">
      {lines.map((l, i) => (
        <div key={i} className={clsx("flex", l.mark === "add" ? "bg-[#13291c]" : l.mark === "del" ? "bg-[#2e1517]" : "")}>
          <span
            className={clsx(
              "w-10 shrink-0 pr-2 text-right select-none",
              l.mark === "add" ? "text-done" : l.mark === "del" ? "text-danger" : "text-subtle",
            )}
            aria-hidden="true"
          >
            {l.mark === "add" ? "+" : l.mark === "del" ? "−" : l.n}
          </span>
          {l.html !== undefined ? (
            <code className="min-w-0 flex-1 pr-2.5 whitespace-pre-wrap text-fg-2 [overflow-wrap:anywhere]" dangerouslySetInnerHTML={{ __html: l.html || " " }} />
          ) : (
            <code className="min-w-0 flex-1 pr-2.5 whitespace-pre-wrap text-fg-2 [overflow-wrap:anywhere]">{l.text || " "}</code>
          )}
        </div>
      ))}
    </div>
  );
}

/** Lines with their highlighting, once loaded. */
function withHtml(lines: { n?: number; text: string; mark?: "add" | "del" }[], html: string[] | null): CodeLine[] {
  return lines.map((l, i) => ({ ...l, html: html?.[i] }));
}

function ReadBody({ path, output, offset }: { path: string; output: string; offset: number | null }) {
  const lines = readLines(output, offset);
  const html = useHighlighted(lines.map((l) => l.text).join("\n"), path);

  return <CodeLines lines={withHtml(lines, html)} label={`Contents of ${path}`} />;
}

function WriteBody({ path, content }: { path: string; content: string }) {
  const lines = content.replace(/\n$/, "").split("\n").map((text, i) => ({ n: i + 1, text }));
  const html = useHighlighted(lines.map((l) => l.text).join("\n"), path);

  return <CodeLines lines={withHtml(lines, html)} label={`Contents of ${path}`} />;
}

function EditBody({ path, edits }: { path: string; edits: { old: string; new: string }[] }) {
  return (
    <div className="flex flex-col gap-2">
      {edits.map((e, i) => (
        <EditHunk key={i} path={path} edit={e} />
      ))}
    </div>
  );
}

function EditHunk({ path, edit }: { path: string; edit: { old: string; new: string } }) {
  const split = (text: string) => (text === "" ? [] : text.replace(/\n$/, "").split("\n"));
  const before = split(edit.old);
  const after = split(edit.new);
  const oldHtml = useHighlighted(before.join("\n"), path);
  const newHtml = useHighlighted(after.join("\n"), path);

  const lines: CodeLine[] = [
    ...before.map((text, i) => ({ text, html: oldHtml?.[i], mark: "del" as const })),
    ...after.map((text, i) => ({ text, html: newHtml?.[i], mark: "add" as const })),
  ];

  return <CodeLines lines={lines} label={`Change to ${path}`} />;
}

/**
 * A file the agent read, wrote or edited: the file name and what happened at
 * a glance; opened, the lines read, the content written or the change.
 */
function FileItem({ item, file, live }: { item: ToolCall; file: FileAccess; live: boolean }) {
  const running = item.output === null && live;
  const slash = file.path.lastIndexOf("/");
  const name = file.path.slice(slash + 1);
  const dir = slash > 0 ? file.path.slice(0, slash) : "";
  const Icon = file.kind === "read" ? FileText : file.kind === "write" ? FilePlus : FilePen;
  const verb = file.kind === "read" ? "Read" : file.kind === "write" ? "Write" : "Edit";
  let detail: React.ReactNode = null;

  if (file.kind === "read" && (file.offset || file.limit)) {
    const from = file.offset ?? 1;
    detail = file.limit ? `lines ${from}–${from + file.limit - 1}` : `from line ${from}`;
  } else if (file.kind === "write") {
    detail = <span className="text-done">+{lineCount(file.content)}</span>;
  } else if (file.kind === "edit") {
    const added = file.edits.reduce((n, e) => n + lineCount(e.new), 0);
    const removed = file.edits.reduce((n, e) => n + lineCount(e.old), 0);
    detail = (
      <>
        <span className="text-done">+{added}</span> <span className="text-danger">−{removed}</span>
      </>
    );
  }

  return (
    <details className="group rounded-lg border border-line bg-surface text-[12px]" aria-label={`${verb} ${file.path}`}>
      <summary className="flex min-h-9 cursor-pointer list-none items-center gap-2 px-2.5 py-1.5 hover:bg-surface-2">
        <ChevronRight size={13} className="shrink-0 text-subtle transition group-open:rotate-90" aria-hidden="true" />
        <Icon size={14} className="shrink-0 text-subtle" aria-hidden="true" />
        <span className="shrink-0 font-medium text-fg-2">{verb}</span>
        <span className="flex min-w-0 items-baseline gap-1.5 font-mono" title={file.path}>
          <span className="shrink-0 text-fg">{name}</span>
          {/* The folder is cut off at its start: its end is the telling part. */}
          {dir && <span className="min-w-0 truncate text-subtle [direction:rtl]">{"\u200e" + dir}</span>}
        </span>
        <span className="flex-1" />
        {detail && <span className="shrink-0 font-mono text-subtle">{detail}</span>}
        {running && <LoaderCircle size={13} className="shrink-0 animate-spin text-working" aria-label="running" />}
        {item.is_error && <span className="shrink-0 text-[#f2a7a7]">failed</span>}
      </summary>
      <div className="border-t border-line px-2.5 py-2">
        {item.is_error ? (
          <pre className="max-h-60 overflow-auto rounded-md bg-[#0d0c0a] p-2.5 font-mono text-[11.5px] whitespace-pre-wrap text-[#f2a7a7]">{item.output}</pre>
        ) : file.kind === "read" ? (
          !item.output?.trim() ? (
            <p className="text-subtle">{running ? "Reading…" : "Nothing read."}</p>
          ) : (
            <ReadBody path={file.path} output={item.output!} offset={file.offset} />
          )
        ) : file.kind === "write" ? (
          <WriteBody path={file.path} content={file.content} />
        ) : (
          <EditBody path={file.path} edits={file.edits} />
        )}
      </div>
    </details>
  );
}

/** What a tool is called in the chat, and its icon. */
interface ToolLabel {
  title: string;
  server?: string;
  icon: typeof Wrench;
}

function toolLabel(name: string): ToolLabel {
  // MCP tools: mcp__<server>__<tool>.
  const mcp = /^mcp__(.+?)__(.+)$/.exec(name);

  if (mcp) return { title: mcp[2]!.replace(/[_-]+/g, " "), server: mcp[1]!.replace(/[_-]+/g, " "), icon: Plug };

  if (/^(Grep|Glob|ToolSearch|grep|find|ls)$/.test(name)) return { title: name === "ToolSearch" ? "Tool search" : name, icon: Search };

  if (/^Web(Fetch|Search)$/.test(name)) return { title: name === "WebFetch" ? "Fetch" : "Web search", icon: Globe };

  if (name === "TodoWrite") return { title: "Todo list", icon: ListTodo };

  if (name === "Skill") return { title: "Skill", icon: Sparkles };

  return { title: name, icon: Wrench };
}

interface Todo {
  content: string;
  status: string;
  activeForm?: string;
}

function todosOf(item: ToolCall): Todo[] | null {
  const todos = list(fields(item.input)?.todos);

  if (item.name !== "TodoWrite" || !todos) return null;

  return todos.flatMap((t) => {
    const todo = fields(t);
    const content = text(todo?.content);
    const status = text(todo?.status);

    return content === undefined || status === undefined ? [] : [{ content, status, activeForm: text(todo?.activeForm) }];
  });
}

function TodoList({ todos }: { todos: Todo[] }) {
  return (
    <ul aria-label="Todos" className="flex flex-col gap-1">
      {todos.map((t, i) => (
        <li key={i} className="flex items-start gap-2">
          {t.status === "completed" ? (
            <CircleCheck size={14} className="mt-0.5 shrink-0 text-done" aria-label="done" />
          ) : t.status === "in_progress" ? (
            <CircleDot size={14} className="mt-0.5 shrink-0 text-working" aria-label="in progress" />
          ) : (
            <Circle size={14} className="mt-0.5 shrink-0 text-subtle" aria-label="to do" />
          )}
          <span className={clsx(t.status === "completed" ? "text-subtle line-through" : t.status === "in_progress" ? "text-fg" : "text-fg-2")}>
            {t.status === "in_progress" && t.activeForm ? t.activeForm : t.content}
          </span>
        </li>
      ))}
    </ul>
  );
}

/** Highlighted HTML of `code` as the language of `path`, once loaded. */
function useHighlightedHtml(code: string, path: string) {
  const [html, setHtml] = useState<string | null>(null);
  useEffect(() => {
    let current = true;
    setHtml(null);
    highlight(code, path).then(
      (h) => current && setHtml(h),
      () => {},
    );

    return () => {
      current = false;
    };
  }, [code, path]);

  return html;
}

const pre = "max-h-80 overflow-auto rounded-md bg-[#0d0c0a] p-2.5 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]";

/** JSON, pretty-printed and highlighted. */
function JsonBlock({ value, label }: { value: unknown; label: string }) {
  const text = JSON.stringify(value, null, 2);
  const html = useHighlightedHtml(text, "value.json");

  return html === null ? (
    <pre aria-label={label} className={clsx(pre, "text-fg-2")}>
      {text}
    </pre>
  ) : (
    <pre aria-label={label} className={clsx(pre, "text-fg-2")} dangerouslySetInnerHTML={{ __html: html }} />
  );
}

/** Stithy's own tools (Claude Code calls them mcp__stithy__…): their text is Markdown, e.g. a review. */
const stithyTools = new Set([
  "get_task", "get_task_document", "set_task_document", "add_task_note", "add_task_link", "press_task_button", "add_review_comment",
  "get_review_threads", "reply_to_review_comment", "resolve_review_comment",
  "get_pr_comments", "assess_pr_comments", "spawn_session",
  "list_spawned_sessions", "wait_for_session", "send_to_session", "stop_session", "ask_user",
]);

const isStithyTool = (name: string) => name.startsWith("mcp__stithy__") || stithyTools.has(name);

/** Text that reads as prose rather than a value: several lines, or a sentence. */
const isProse = (s: string) => s.includes("\n") || (s.length > 60 && s.includes(" "));

/**
 * A tool's input as labelled fields: text as text, anything else as JSON;
 * with `prose`, longer text is rendered as Markdown.
 */
function InputFields({ input, prose }: { input: unknown; prose?: boolean }) {
  if (input === null || input === undefined) return null;

  const object = fields(input);

  if (!object) return <JsonBlock value={input} label="Input" />;
  const shown = Object.entries(object).filter(([, v]) => v !== null && v !== undefined && v !== "");

  if (!shown.length) return null;

  return (
    <dl aria-label="Input" className="grid grid-cols-[minmax(0,max-content)_minmax(0,1fr)] gap-x-3 gap-y-1">
      {shown.map(([key, value]) => (
        <div key={key} className="contents">
          <dt className="text-subtle">{key.replace(/_/g, " ")}</dt>
          <dd className="min-w-0">
            <InputValue name={key} value={value} prose={prose} />
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** One field of a tool's input. */
function InputValue({ name, value, prose }: { name: string; value: Raw; prose?: boolean }) {
  const string = text(value);
  const scalar = num(value) ?? bool(value);

  if (string !== undefined && prose && isProse(string)) {
    return (
      <div className="max-h-80 overflow-auto rounded-md border border-line bg-surface-2/40 px-2.5 py-1.5 text-[12.5px]">
        <Markdown className="text-fg-2">{string}</Markdown>
      </div>
    );
  }

  if (string !== undefined && !string.includes("\n")) return <span className="font-mono text-fg-2 [overflow-wrap:anywhere]">{string}</span>;

  if (string !== undefined) return <pre className={clsx(pre, "max-h-40 text-fg-2")}>{string}</pre>;

  if (scalar !== undefined) return <span className="font-mono text-fg-2">{String(scalar)}</span>;

  return <JsonBlock value={value} label={name} />;
}

/** A tool's result: JSON pretty-printed (MCP tools often answer with it), else text. */
function ToolOutput({ output, error }: { output: string; error: boolean }) {
  const trimmed = output.trim();
  let json: unknown = undefined;

  if (!error && /^[[{]/.test(trimmed)) {
    try {
      json = JSON.parse(trimmed);
    } catch {
      // Not JSON after all.
    }
  }

  if (json !== undefined) return <JsonBlock value={json} label="Output" />;

  return (
    <pre aria-label="Output" className={clsx(pre, error ? "text-[#f2a7a7]" : "text-fg-2")}>
      {output || "(no output)"}
    </pre>
  );
}

function ToolItem({ item, live, onOpenSubagent }: { item: ToolCall; live: boolean; onOpenSubagent?: (agentId: string) => void }) {
  const running = item.output === null && live;
  const label = toolLabel(item.name);
  const todos = todosOf(item);
  const Icon = item.subagent ? Bot : label.icon;
  const detail = todos ? `${todos.filter((t) => t.status === "completed").length} of ${todos.length} done` : item.summary;
  // Stithy refuses the agent's own question tool and puts the questions on the task instead.
  const onTask = item.is_error && !!item.output?.includes("Stithy has put your questions to the user on the task");
  const failed = item.is_error && !onTask;

  return (
    <div className="rounded-lg border border-line bg-surface text-[12px]" role="group" aria-label={`Tool: ${label.title}`}>
      <details className="group">
        <summary className="flex min-h-9 cursor-pointer list-none items-center gap-2 px-2.5 py-1.5 hover:bg-surface-2">
          <ChevronRight size={13} className="shrink-0 text-subtle transition group-open:rotate-90" aria-hidden="true" />
          <Icon size={14} className={clsx("shrink-0", item.subagent ? "text-accent" : "text-subtle")} aria-hidden="true" />
          {label.server && <span className="shrink-0 rounded bg-surface-2 px-1.5 py-px text-[11px] text-muted">{label.server}</span>}
          <span className="shrink-0 font-medium text-fg-2 first-letter:uppercase">{label.title}</span>
          {detail && <span className={clsx("min-w-0 truncate text-muted", !todos && "font-mono")}>{detail}</span>}
          <span className="flex-1" />
          {running && <LoaderCircle size={13} className="shrink-0 animate-spin text-working" aria-label="running" />}
          {failed && <span className="shrink-0 text-[#f2a7a7]">failed</span>}
          {onTask && <span className="shrink-0 text-waiting">asked on the task</span>}
        </summary>
        <div className="flex flex-col gap-2 border-t border-line px-2.5 py-2">
          {todos ? <TodoList todos={todos} /> : <InputFields input={item.input} prose={isStithyTool(item.name)} />}
          {onTask ? (
            <p className="text-muted">The questions are on the task; answer them there, and the answers go to the agent.</p>
          ) : (
            item.output !== null && !todos && <ToolOutput output={item.output} error={item.is_error} />
          )}
        </div>
      </details>
      {item.subagent && onOpenSubagent && (
        <button
          type="button"
          onClick={() => onOpenSubagent(item.subagent!)}
          className="flex w-full items-center gap-1.5 border-t border-line px-2.5 py-1.5 text-left text-accent hover:bg-surface-2"
        >
          Open sub-agent conversation <ChevronRight size={13} aria-hidden="true" />
        </button>
      )}
    </div>
  );
}

/**
 * The items said by `until`: the conversation up to the first item after it.
 * Items without a time (thinking, notices) belong with the one before.
 */
function upTo(items: ChatItem[], until: number | undefined): ChatItem[] {
  if (until === undefined) return items;

  const end = items.findIndex((it) => {
    const ts = "ts" in it && it.ts ? Date.parse(it.ts) / 1000 : NaN;

    return ts > until;
  });

  return end < 0 ? items : items.slice(0, end);
}
