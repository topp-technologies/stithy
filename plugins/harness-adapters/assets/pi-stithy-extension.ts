// Stithy instrumentation for pi, loaded with `pi -e <this file>`.
//
// 1. Reports lifecycle events to the Stithy daemon so the web UI can show what
//    the agent is doing.
// 2. Registers Stithy's agent tools (task documents, spawning sessions, ...),
//    fetched from the daemon, so pi gets what Claude Code gets over MCP.
// 3. Attaches the images Stithy lists in a prompt (files sent along from the
//    web UI) to the prompt, as pasting them into pi's own editor would not.
// 4. Keeps the mode Stithy switches the agent to: "default" is pi as it is,
//    "plan" only reads (no edit or write, read-only shell commands).
// 5. In a chat (pi --mode rpc behind Stithy's translator), asks before tools
//    that change things, so Stithy's modes decide, and takes its mode from
//    the /stithy-mode command the translator sends.

const hookUrl = process.env.STITHY_HOOK_URL;
const agentUrl = process.env.STITHY_AGENT_URL;
const token = process.env.STITHY_HOOK_TOKEN;
const attachmentsDir = process.env.STITHY_ATTACHMENTS_DIR;
const startMode = process.env.STITHY_PI_MODE === "plan" ? "plan" : "default";
// A read-only library agent: like plan mode, for good, whatever the mode.
const readOnly = process.env.STITHY_READ_ONLY === "1";
const chat = process.env.STITHY_PI_CHAT === "1";

/** Tools that only look, which a chat runs without asking. */
const lookTools = new Set(["read", "grep", "find", "ls"]);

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

function lastAssistant(ctx: any): any {
  try {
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
function turnEnd(ctx: any): Record<string, unknown> {
  const message = lastAssistant(ctx);
  const reason = message?.stopReason;
  if (reason !== "length" && reason !== "error") return {};
  return { stop_reason: reason, error_message: message.errorMessage, output_tokens: message.usage?.output };
}

function lastAssistantText(ctx: any): string | undefined {
  const content = lastAssistant(ctx)?.content;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return undefined;
  return content
    .filter((b: any) => b?.type === "text" && typeof b.text === "string")
    .map((b: any) => b.text)
    .join("\n");
}

/** Tools that change files, off in plan mode. */
const writeTools = new Set(["edit", "write"]);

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

/**
 * Whether a shell command only reads: each part starts with an allowlisted
 * command, and nothing writes through a redirect or a flag. Errs on the side
 * of no: a blocked command only means the agent tries another way.
 */
export function isReadOnlyCommand(command: string): boolean {
  if (/`|\$\(|<\(|>\(/.test(command)) return false;
  // Output may only go to /dev/null or another stream.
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
      // Printing lines only ("sed -n '1,80p' file"); other scripts can write files.
      if (cmd === "sed") return args[0] === "-n" && /^['"]?[0-9$,/ ]*p['"]?$/.test(args[1] ?? "");
      if (cmd === "sort") return !args.some((a) => /^(-o|--output)/.test(a));
      if (cmd === "find" || cmd === "fd") return !args.some((a) => /^-(delete|exec|execdir|ok|fprint)|^--exec/.test(a));
      return true;
    });
}

const planNote = `[Stithy: plan mode]
You are in plan mode: look around and make a plan, but change nothing yet.
The edit and write tools are off, and the shell only runs read-only commands (cat, grep, find, ls, git log/diff/show, ...).
End with the plan as a numbered list. The user switches out of plan mode to have it carried out.`;

const workNote = `[Stithy: plan mode is off]
You may change files and run any command again.`;

interface ToolSpec {
  name: string;
  description: string;
  input_schema: Record<string, unknown>;
}

export default async function (pi: any) {
  if (!hookUrl || !token) return;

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
      mode,
      context,
      ...extra,
    });
    // One after another, so the daemon sees events in order (a fast turn's
    // agent_settled must not overtake its agent_start).
    delivery = delivery.then(() => post(body));
  };

  pi.on("input", async (e: any) => {
    const images = await attachedImages(e.text ?? "");
    if (images.length === 0) return { action: "continue" };
    return { action: "transform", text: e.text, images: [...(e.images ?? []), ...images] };
  });

  // Modes.
  let mode = startMode;
  let toolsBeforePlan: string[] | undefined;
  // Whether the agent still has to hear that plan mode ended.
  let leftPlan = false;
  let latestCtx: any;

  const showMode = (ctx: any) => {
    try {
      const status = mode === "plan" ? "⏸ plan mode" : readOnly ? "read-only" : undefined;
      ctx?.ui?.setStatus?.("stithy-mode", status && ctx.ui.theme.fg("warning", status));
    } catch {
      // The footer is a nicety.
    }
  };
  const restrictTools = () => {
    toolsBeforePlan = pi.getActiveTools();
    pi.setActiveTools(toolsBeforePlan!.filter((name) => !writeTools.has(name)));
  };
  const setMode = (next: string, ctx: any) => {
    if (next === mode) return;
    mode = next;
    if (mode === "plan") {
      restrictTools();
      leftPlan = false;
    } else if (!readOnly) {
      const restored = (toolsBeforePlan ?? ["edit", "write"]).filter((name) => writeTools.has(name));
      pi.setActiveTools([...new Set([...pi.getActiveTools(), ...restored])]);
      toolsBeforePlan = undefined;
      leftPlan = true;
    }
    showMode(ctx);
    send("mode", ctx);
  };

  // Waits for Stithy to ask for another mode (a long poll), for as long as the session runs.
  let polling: AbortController | undefined;
  const followModeRequests = async (stop: AbortSignal) => {
    while (!stop.aborted && agentUrl) {
      try {
        const res = await fetch(`${agentUrl}/mode?current=${mode}`, {
          headers: { "x-stithy-hook-token": token },
          signal: AbortSignal.any([stop, AbortSignal.timeout(40_000)]),
        });
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const next = (await res.json()).mode;
        if (next === "plan" || next === "default") setMode(next, latestCtx);
      } catch {
        if (stop.aborted) return;
        await new Promise((resolve) => setTimeout(resolve, 3000));
      }
    }
  };

  pi.on("session_start", (e: any, ctx: any) => {
    latestCtx = ctx;
    if (mode === "plan" && !toolsBeforePlan) restrictTools();
    showMode(ctx);
    send("session_start", ctx, { reason: e.reason });
    if (chat) return;
    polling?.abort();
    polling = new AbortController();
    followModeRequests(polling.signal);
  });
  if (chat) {
    pi.registerCommand("stithy-mode", {
      description: "Stithy's mode for this chat: default or plan",
      handler: async (args: string, ctx: any) => {
        const next = String(args ?? "").trim();
        if (next === "plan" || next === "default") setMode(next, ctx);
      },
    });
  }
  // Stithy's own tools, which run without asking.
  const stithyTools = new Set<string>();
  pi.on("tool_call", async (e: any, ctx: any) => {
    if (mode !== "plan" && !readOnly) return chat ? ask(e, ctx) : undefined;
    const why = readOnly ? "This agent is read-only" : "Plan mode";
    if (writeTools.has(e.toolName)) {
      return {
        block: true,
        reason: readOnly ? `${why}: it may not change files.` : `${why}: changes are off. Put the change into the plan instead.`,
      };
    }
    if (e.toolName === "bash" && !isReadOnlyCommand(String(e.input?.command ?? ""))) {
      return { block: true, reason: `${why}: only read-only commands run (cat, grep, find, ls, git log/diff/show, ...).` };
    }
    return chat ? ask(e, ctx) : undefined;
  });
  // Asks Stithy, through the translator, which answers as the chat's mode says or asks the user.
  const ask = async (e: any, ctx: any) => {
    if (lookTools.has(e.toolName) || stithyTools.has(e.toolName)) return undefined;
    const title = JSON.stringify({ stithy_permission: { toolCallId: e.toolCallId, toolName: e.toolName, input: e.input } });
    const answer = await ctx?.ui?.select?.(title, ["Allow", "Always allow", "Reject"]);
    if (answer === "Allow" || answer === "Always allow") return undefined;
    return { block: true, reason: "The user turned this down. Ask them what to do instead." };
  };
  pi.on("before_agent_start", async (e: any) => {
    if (e.messageType !== "user") return undefined;
    if (mode === "plan") return { message: { customType: "stithy-mode", content: planNote, display: false } };
    if (!leftPlan) return undefined;
    leftPlan = false;
    return { message: { customType: "stithy-mode", content: workNote, display: false } };
  });
  // Only the latest note about the mode stays in what the model reads.
  pi.on("context", async (e: any) => {
    const notes = e.messages.filter((m: any) => m.customType === "stithy-mode");
    if (notes.length < 2) return undefined;
    const latest = notes[notes.length - 1];
    return { messages: e.messages.filter((m: any) => m.customType !== "stithy-mode" || m === latest) };
  });

  pi.on("agent_start", (_e: any, ctx: any) => send("agent_start", ctx));
  pi.on("tool_execution_start", (e: any, ctx: any) =>
    send("tool_execution_start", ctx, { tool_name: e.toolName, summary: summarize(e.args) }),
  );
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
  pi.on("ui_prompt_start", (e: any, ctx: any) => send("ui_prompt_start", ctx, { title: e.title }));
  pi.on("ui_prompt_end", (_e: any, ctx: any) => send("ui_prompt_end", ctx));
  pi.on("agent_settled", (_e: any, ctx: any) =>
    send("agent_settled", ctx, { last_message: lastAssistantText(ctx), ...turnEnd(ctx) }),
  );
  pi.on("session_shutdown", (e: any, ctx: any) => {
    polling?.abort();
    send("session_shutdown", ctx, { reason: e.reason });
  });

  if (!agentUrl) return;
  let Type: any;
  let tools: ToolSpec[] = [];
  try {
    ({ Type } = await import("typebox"));
    const res = await fetch(`${agentUrl}/tools`, {
      headers: { "x-stithy-hook-token": token },
      signal: AbortSignal.timeout(3000),
    });
    if (res.ok) tools = (await res.json()).tools ?? [];
  } catch {
    return;
  }
  for (const tool of tools) {
    stithyTools.add(tool.name);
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
