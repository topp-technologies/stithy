// Stithy instrumentation for Oh My Pi (omp), loaded with `omp -e <this file>`.
//
// 1. Reports lifecycle events to the Stithy daemon so the web UI can show what
//    the agent is doing: turns, tool calls, approvals it waits for, a plan
//    ready for review.
// 2. Registers Stithy's agent tools (task documents, spawning sessions, ...),
//    fetched from the daemon, so omp gets what Claude Code gets over MCP.
//    Questions go through Stithy's `ask_user`, so omp's own `ask` is off.
// 3. Attaches the images Stithy lists in a prompt (files sent along from the
//    web UI) to the prompt.
// 4. Keeps the mode Stithy switches the agent to: omp's approval modes
//    (always-ask, write, yolo), Plan, which only reads (as Stithy's pi
//    extension does), and omp-plan, omp's own plan mode, whose plan review
//    Stithy answers: leaving the mode carries the plan out, a prompt sent
//    meanwhile refines it. omp's plan mode entered in omp counts as omp-plan.

const hookUrl = process.env.STITHY_HOOK_URL;
const agentUrl = process.env.STITHY_AGENT_URL;
const token = process.env.STITHY_HOOK_TOKEN;
const attachmentsDir = process.env.STITHY_ATTACHMENTS_DIR;
const modes = ["always-ask", "write", "yolo", "plan", "omp-plan"];
const startMode = modes.includes(process.env.STITHY_OMP_MODE ?? "") ? process.env.STITHY_OMP_MODE! : undefined;
// A read-only library agent: it may look, never change, whatever the mode.
const readOnly = process.env.STITHY_READ_ONLY === "1";

const imageTypes: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
};

/** The images among the files a prompt lists, one path per line ("- <path>"). */
async function attachedImages(text: string): Promise<any[]> {
  if (!attachmentsDir) return [];
  const { readFile } = await import("node:fs/promises");
  const images: any[] = [];
  for (const line of text.split("\n")) {
    const path = line.replace(/^- /, "").trim();
    if (!path.startsWith(`${attachmentsDir}/`) || path.includes("/../")) continue;
    const mimeType = imageTypes[path.slice(path.lastIndexOf(".") + 1).toLowerCase()];
    if (!mimeType) continue;
    try {
      images.push({ type: "image", mimeType, data: (await readFile(path)).toString("base64") });
    } catch {
      // The path stays in the text; the model can still try to read it.
    }
  }
  return images;
}

function summarize(args: unknown): string | undefined {
  if (!args || typeof args !== "object") return undefined;
  const a = args as Record<string, unknown>;
  for (const key of ["command", "path", "file_path", "pattern", "query", "url"]) {
    if (typeof a[key] === "string") return a[key] as string;
  }
  return undefined;
}

function lastAssistant(messages: any[] | undefined, ctx: any): any {
  try {
    for (let i = (messages?.length ?? 0) - 1; i >= 0; i--) {
      if (messages![i]?.role === "assistant") return messages![i];
    }
    const branch: any[] = ctx?.sessionManager?.getBranch?.() ?? [];
    for (let i = branch.length - 1; i >= 0; i--) {
      const entry = branch[i];
      if (entry?.type === "message" && entry.message?.role === "assistant") return entry.message;
    }
  } catch {
    // Reporting must never break the agent.
  }
  return undefined;
}

/** How the turn ended, when it didn't finish normally: cut off at the output limit, or failed. */
function turnEnd(message: any): Record<string, unknown> {
  const reason = message?.stopReason;
  if (reason !== "length" && reason !== "error") return {};
  return { stop_reason: reason, error_message: message.errorMessage, output_tokens: message.usage?.output };
}

function textOf(message: any): string | undefined {
  const content = message?.content;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return undefined;
  return content
    .filter((b: any) => b?.type === "text" && typeof b.text === "string")
    .map((b: any) => b.text)
    .join("\n");
}

/** Tools that change files or run code, off for a read-only agent. */
const writeTools = new Set(["edit", "write", "ast_edit", "eval", "memory_edit", "manage_skill"]);

/** Commands that only read, as the first word of each part of a shell command. */
const readOnlyCommands = new Set([
  "cat", "head", "tail", "less", "more", "grep", "rg", "ag", "find", "fd", "ls", "tree", "pwd", "echo",
  "printf", "wc", "sort", "uniq", "cut", "tr", "diff", "cmp", "file", "stat", "du", "df", "which", "whereis",
  "type", "realpath", "dirname", "basename", "uname", "whoami", "id", "date", "printenv", "jq", "sed", "nl",
  "column", "bat", "eza", "true", "false", "test", "[", "cd",
]);
const readOnlyGit = new Set([
  "status", "log", "diff", "show", "branch", "blame", "grep", "ls-files", "ls-tree", "rev-parse", "describe",
  "shortlog", "reflog", "remote", "tag", "cat-file", "merge-base",
]);

/** Whether a shell command only reads (as in Stithy's pi extension). */
export function isReadOnlyCommand(command: string): boolean {
  if (/`|\$\(|<\(|>\(/.test(command)) return false;
  if (command.replace(/[0-9&]?>{1,2}\s*\/dev\/null|[0-9]?>&[0-9]/g, "").includes(">")) return false;
  return command
    .split(/&&|\|\||[;|\n]/)
    .map((part) => part.trim().split(/\s+/))
    .filter((words) => words[0])
    .every(([cmd, ...args]) => {
      if (cmd === "git") {
        const sub = args.find((a) => !a.startsWith("-"));
        return (
          sub !== undefined &&
          readOnlyGit.has(sub) &&
          !args.some((a) => /^(-d|-D|--delete|-m|-M|--move|-a|--add|--set-url|--output)/.test(a))
        );
      }
      if (!readOnlyCommands.has(cmd)) return false;
      if (cmd === "sed") return args[0] === "-n" && /^['"]?[0-9$,/ ]*p['"]?$/.test(args[1] ?? "");
      if (cmd === "sort") return !args.some((a) => /^(-o|--output)/.test(a));
      if (cmd === "find" || cmd === "fd") return !args.some((a) => /^-(delete|exec|execdir|ok|fprint)|^--exec/.test(a));
      return true;
    });
}

interface ToolSpec {
  name: string;
  description: string;
  input_schema: Record<string, unknown>;
}

export default async function (pi: any) {
  if (!hookUrl || !token) return;

  // omp's approval mode, read on every tool call; overriding it is what `--approval-mode` does.
  let approval: any;
  try {
    const { cfgToolsApprovalMode } = await import("@oh-my-pi/pi-coding-agent/tools/settings");
    const settings = pi.pi?.settings ?? (await import("@oh-my-pi/pi-coding-agent")).settings;
    approval = {
      get: () => cfgToolsApprovalMode.get(settings),
      set: (mode: string) => cfgToolsApprovalMode.override(settings, mode),
    };
  } catch (e) {
    console.error(`Stithy: omp's approval mode can't be changed from here: ${e}`);
  }

  // Retries a few times when the daemon is busy or restarting; a lost event
  // would leave the session showing a state it has left.
  const post = async (body: string) => {
    for (let attempt = 1; attempt <= 4; attempt++) {
      try {
        const res = await fetch(hookUrl, {
          method: "POST",
          headers: { "content-type": "application/json", "x-stithy-hook-token": token },
          body,
          signal: AbortSignal.timeout(5000),
        });
        if (res.status < 500) return;
      } catch {
        // Retried below.
      }
      await new Promise((resolve) => setTimeout(resolve, 500 * attempt));
    }
  };
  let delivery = Promise.resolve();

  let latestCtx: any;
  let pendingReview: string | undefined;

  // Stithy's Plan: only reads, from the first turn on, enforced here. omp's own
  // plan mode isn't entered for it: that one ends in omp's plan review, which
  // waits in the terminal instead of ending the turn as a workflow needs.
  let planning = startMode === "plan";
  // omp's own plan mode, kept while Stithy wants it (omp-plan).
  let native = startMode === "omp-plan";
  const ompPlanActive = (ctx: any): boolean => {
    try {
      return ctx?.sessionModes?.getState?.().plan?.status === "active";
    } catch {
      return false;
    }
  };

  /** The mode: Plan while Stithy keeps it, else omp's approval mode. */
  const currentMode = (ctx?: any): string | undefined => {
    if (planning) return "plan";
    if (native || ompPlanActive(ctx ?? latestCtx)) return "omp-plan";
    try {
      return approval?.get();
    } catch {
      return undefined;
    }
  };

  const send = (event: string, ctx: any, extra: Record<string, unknown> = {}) => {
    let sessionId: string | undefined;
    let sessionFile: string | undefined;
    try {
      sessionId = ctx?.sessionManager?.getSessionId?.();
      sessionFile = ctx?.sessionManager?.getSessionFile?.();
    } catch {
      sessionId = undefined;
    }
    let context: any;
    try {
      context = ctx?.getContextUsage?.();
    } catch {
      context = undefined;
    }
    const body = JSON.stringify({
      hook_event_name: event,
      session_id: sessionId,
      session_file: sessionFile,
      mode: currentMode(ctx),
      context,
      ...extra,
    });
    // One after another, so the daemon sees events in order.
    delivery = delivery.then(() => post(body));
  };

  pi.on("input", async (e: any) => {
    const images = await attachedImages(e.text ?? "");
    if (images.length === 0) return undefined;
    return { text: e.text, images: [...(e.images ?? []), ...images] };
  });

  // Leaving Plan also leaves omp's own plan mode, if it was entered in omp;
  // tried again until omp lets it (not in the middle of a turn).
  let syncing: ReturnType<typeof setTimeout> | undefined;
  const syncPlan = async () => {
    syncing = undefined;
    const ctx = latestCtx;
    const modesApi = ctx?.sessionModes;
    if (!modesApi) return;
    if (native) {
      // omp-plan: enter omp's plan mode once omp lets it.
      if (ompPlanActive(ctx)) return;
      try {
        const result = await modesApi.set({ mode: "plan", action: "enter" });
        if (result?.ok !== false) return;
      } catch {
        // Tried again below.
      }
      syncing ??= setTimeout(syncPlan, 1000);
      return;
    }
    if (planning || !ompPlanActive(ctx)) return;
    try {
      if (!planning && pendingReview) {
        // Leaving plan mode with a plan to review carries the plan out.
        ctx.resolvePlanReview?.(pendingReview, "execute");
        pendingReview = undefined;
        return;
      }
      const result = await modesApi.set({ mode: "plan", action: "exit" });
      if (result?.ok) return;
    } catch {
      // Tried again below.
    }
    syncing ??= setTimeout(syncPlan, 1000);
  };
  // Whether the model still has to hear that Plan ended.
  let leftPlan = false;
  const setMode = (next: string) => {
    native = next === "omp-plan";
    if (native) {
      leftPlan ||= planning;
      planning = false;
    } else if (next === "plan") {
      planning = true;
      leftPlan = false;
    } else {
      leftPlan ||= planning;
      planning = false;
      approval?.set(next);
    }
    void syncPlan();
    send("mode", latestCtx);
  };
  if (startMode && startMode !== "plan" && startMode !== "omp-plan") approval?.set(startMode);

  // What the model is told in Plan (omp's own plan mode tells it itself).
  const planNote = `[Stithy: plan mode]
You are in plan mode: look around and make a plan, but change nothing yet.
Editing tools are off, and the shell only runs read-only commands (cat, grep, find, ls, git log/diff/show, ...).
End with the plan as a numbered list. The user switches out of plan mode to have it carried out.`;
  const workNote = `[Stithy: plan mode is off]
You may change files and run any command again.`;
  pi.on("before_agent_start", async (_e: any, ctx: any) => {
    if (planning) {
      if (ompPlanActive(ctx)) return undefined;
      return { message: { customType: "stithy-mode", content: planNote, display: false } };
    }
    if (!leftPlan) return undefined;
    leftPlan = false;
    return { message: { customType: "stithy-mode", content: workNote, display: false } };
  });
  // Only the latest note stays in what the model reads.
  pi.on("context", async (e: any) => {
    const notes = (e.messages ?? []).filter((m: any) => m.customType === "stithy-mode");
    if (notes.length < 2) return undefined;
    const latest = notes[notes.length - 1];
    return { messages: e.messages.filter((m: any) => m.customType !== "stithy-mode" || m === latest) };
  });

  // Waits for Stithy to ask for another mode (a long poll), for as long as the session runs.
  let polling: AbortController | undefined;
  const followModeRequests = async (stop: AbortSignal) => {
    while (!stop.aborted && agentUrl) {
      try {
        const current = currentMode(latestCtx) ?? "";
        const res = await fetch(`${agentUrl}/mode?current=${encodeURIComponent(current)}`, {
          headers: { "x-stithy-hook-token": token },
          signal: AbortSignal.any([stop, AbortSignal.timeout(40_000)]),
        });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const next = (await res.json()).mode;
        if (modes.includes(next) && next !== currentMode()) setMode(next);
      } catch {
        if (stop.aborted) return;
        await new Promise((resolve) => setTimeout(resolve, 3000));
      }
    }
  };

  pi.on("session_start", async (_e: any, ctx: any) => {
    latestCtx = ctx;
    // One way to ask the user: Stithy's ask_user, which puts the question on the task.
    // A read-only agent doesn't get the tools that change things.
    try {
      const off = (name: string) => (agentUrl && name === "ask") || (readOnly && writeTools.has(name));
      pi.setActiveTools(pi.getActiveTools().filter((name: string) => !off(name)));
    } catch {
      // omp keeps its own; tool_call still blocks the writing ones.
    }
    void syncPlan();
    send("session_start", ctx);
    polling?.abort();
    polling = new AbortController();
    followModeRequests(polling.signal);
  });
  pi.on("session_switch", (_e: any, ctx: any) => {
    latestCtx = ctx;
    send("session_start", ctx);
  });
  // omp's plan mode asks before writing; Stithy's Plan only reads, as pi's does.
  // Writing omp's own plan file stays allowed.
  const planFile = (ctx: any): string | undefined => {
    try {
      return ctx?.sessionModes?.getState?.().plan?.planFilePath;
    } catch {
      return undefined;
    }
  };
  pi.on("tool_call", async (e: any, ctx: any) => {
    if (!readOnly && !planning) return undefined;
    const why = readOnly ? "This agent is read-only" : "Plan mode";
    const path = String(e.input?.path ?? e.input?.file_path ?? "");
    const plan = planFile(ctx ?? latestCtx);
    if (planning && !readOnly && plan && path && (path === plan || plan.endsWith(`/${path}`))) return undefined;
    if (writeTools.has(e.toolName)) {
      return {
        block: true,
        reason: readOnly ? `${why}: it may not change files.` : `${why}: changes are off. Put the change into the plan instead.`,
      };
    }
    if (e.toolName === "bash" && !isReadOnlyCommand(String(e.input?.command ?? ""))) {
      return { block: true, reason: `${why}: only read-only commands run (cat, grep, find, ls, git log/diff/show, ...).` };
    }
    return undefined;
  });

  pi.on("agent_start", (_e: any, ctx: any) => {
    latestCtx = ctx;
    send("agent_start", ctx);
  });
  // What each call does, for its approval prompt.
  const calls = new Map<string, string>();
  pi.on("tool_execution_start", (e: any, ctx: any) => {
    const what = summarize(e.args);
    if (what && e.toolCallId) calls.set(e.toolCallId, what);
    if (calls.size > 50) calls.delete(calls.keys().next().value);
    send("tool_execution_start", ctx, { tool_name: e.toolName, summary: what ?? e.intent });
  });
  // Streaming and long tools send no other events; a sign of life now and
  // then keeps Stithy from taking a long answer for a stuck agent.
  let lastProgress = 0;
  const progress = (ctx: any) => {
    const now = Date.now();
    if (now - lastProgress < 60_000) return;
    lastProgress = now;
    send("progress", ctx);
  };
  pi.on("message_update", (_e: any, ctx: any) => progress(ctx));
  pi.on("tool_execution_update", (_e: any, ctx: any) => progress(ctx));
  pi.on("tool_approval_requested", (e: any, ctx: any) =>
    send("tool_approval_requested", ctx, { tool_name: e.toolName, reason: e.reason ?? calls.get(e.toolCallId) }),
  );
  pi.on("tool_approval_resolved", (_e: any, ctx: any) => send("tool_approval_resolved", ctx));
  // Stithy's answer to omp's plan review (a long poll while one waits; the
  // adapter's follow_up makes it of what is sent): execute carries the plan
  // out, refine revises it with the feedback.
  let answering: AbortController | undefined;
  const followReviewAnswers = async (stop: AbortSignal) => {
    while (!stop.aborted && agentUrl && pendingReview) {
      try {
        const res = await fetch(`${agentUrl}/answer`, {
          headers: { "x-stithy-hook-token": token },
          signal: AbortSignal.any([stop, AbortSignal.timeout(40_000)]),
        });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const answer = await res.json();
        if ((answer.choice === "execute" || answer.choice === "refine") && pendingReview) {
          const id = pendingReview;
          if (answer.choice === "execute") native = false;
          latestCtx?.resolvePlanReview?.(id, answer.choice, answer.feedback ? { feedback: answer.feedback } : undefined);
          return;
        }
      } catch {
        if (stop.aborted) return;
        await new Promise((resolve) => setTimeout(resolve, 3000));
      }
    }
  };
  pi.on("plan_review_requested", (e: any, ctx: any) => {
    latestCtx = ctx;
    pendingReview = e.reviewId;
    send("plan_review_requested", ctx, { title: e.title, plan: e.planContent });
    answering?.abort();
    answering = new AbortController();
    void followReviewAnswers(answering.signal);
  });
  pi.on("plan_review_resolved", (e: any, ctx: any) => {
    if (pendingReview === e.reviewId) pendingReview = undefined;
    answering?.abort();
    send("plan_review_resolved", ctx, { choice: e.choice });
  });
  // Plan mode entered or left in omp itself (its /plan, approving the plan review): Stithy follows.
  pi.on("mode_changed", (e: any, ctx: any) => {
    const was = e.previous?.plan?.status === "active";
    const now = e.state?.plan?.status === "active";
    // Entered in omp, or left by approving its review: Stithy follows.
    if (was !== now && !syncing) native = now;
    send("mode", ctx);
  });
  pi.on("agent_end", async (e: any, ctx: any) => {
    latestCtx = ctx;
    // More is coming: an automatic continuation or background work.
    if (e.willContinue) return;
    const message = lastAssistant(e.messages, ctx);
    // In omp's plan mode the turn may end to open the plan review: that
    // review ends the turn for Stithy, with the plan as its answer.
    if (native || ompPlanActive(ctx)) {
      await new Promise((resolve) => setTimeout(resolve, 1500));
      if (pendingReview) return;
    }
    send("agent_end", ctx, { last_message: textOf(message), ...turnEnd(message) });
    void syncPlan();
  });
  pi.on("session_shutdown", (_e: any, ctx: any) => {
    polling?.abort();
    send("session_shutdown", ctx);
  });

  if (!agentUrl) return;
  const Type = pi.typebox?.Type;
  let tools: ToolSpec[] = [];
  try {
    const res = await fetch(`${agentUrl}/tools`, {
      headers: { "x-stithy-hook-token": token },
      signal: AbortSignal.timeout(3000),
    });
    if (res.ok) tools = (await res.json()).tools ?? [];
  } catch {
    return;
  }
  if (!Type) return;
  for (const tool of tools) {
    pi.registerTool({
      name: `stithy_${tool.name}`,
      label: `Stithy: ${tool.name}`,
      description: tool.description,
      parameters: Type.Unsafe(tool.input_schema),
      async execute(_id: string, params: unknown, signal: AbortSignal | undefined) {
        const res = await fetch(`${agentUrl}/tools/${tool.name}`, {
          method: "POST",
          headers: { "content-type": "application/json", "x-stithy-hook-token": token },
          body: JSON.stringify(params ?? {}),
          signal,
        });
        const body = await res.json().catch(() => ({ text: `HTTP ${res.status}` }));
        if (!res.ok || body.is_error) throw new Error(body.text ?? body.message ?? `HTTP ${res.status}`);
        return { content: [{ type: "text", text: body.text }], details: undefined };
      },
    });
  }
}
