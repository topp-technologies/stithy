// A tiny stand-in for Claude Code: it accepts the same command line, reports
// the hook events Stithy listens to, and echoes every line typed into it.
// "work …" and "ask …" lines fake tool steps and a permission prompt; "fail …" reports a failure.
// `write <file> <text>` creates a file in the working directory. With a file
// named `fake-transcripts` in its config dir (~/.claude) it also keeps a
// transcript there, like Claude does. Like Claude, it turns a pasted image
// path into "[Image #N]" and sends the image with the next prompt.
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const args = process.argv.slice(2);

if (args.includes("--version")) {
  console.log("0.0.0 (Stithy test harness)");
  process.exit(0);
}

const option = (name) => {
  const i = args.indexOf(name);

  return i >= 0 ? args[i + 1] : undefined;
};

const sessionId = option("--session-id") ?? option("--resume") ?? "fake-session";
const hook = JSON.parse(option("--settings") ?? "{}").hooks?.SessionStart?.[0]?.hooks?.[0]?.command;
const dash = args.indexOf("--");
const firstPrompt = dash >= 0 ? args.slice(dash + 1).join(" ") : "";

const configDir = process.env.CLAUDE_CONFIG_DIR ?? join(homedir(), ".claude");

// Tests read how Stithy started it: `launches/<Stithy session id>.json` in the config dir.
if (process.env.STITHY_SESSION_ID) {
  mkdirSync(join(configDir, "launches"), { recursive: true });
  // The token lets a test call Stithy's tools as this agent would.
  const keep = ["STITHY_AGENT_URL", "STITHY_HOOK_TOKEN"];
  // E2E_*: what a test's project sets up for its agents (its .envrc).
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => keep.includes(k) || k.startsWith("E2E_")));
  const fields = { args, env, prompt: firstPrompt };
  const instructions = option("--append-system-prompt");

  // As a chat they come with the first message; a second start (a resume) keeps them, as Claude's transcript does.
  if (instructions !== undefined) fields.instructions = instructions;

  launched(fields);
}

/** Writes (or adds to) what tests read about the launch: as a chat the instructions and the prompt come later. */
function launched(fields) {
  if (!process.env.STITHY_SESSION_ID) return;
  const file = join(configDir, "launches", `${process.env.STITHY_SESSION_ID}.json`);
  const before = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
  writeFileSync(file, JSON.stringify({ ...before, ...fields }));
}

const transcript = existsSync(join(configDir, "fake-transcripts"))
  ? join(configDir, "projects", process.cwd().replace(/[^A-Za-z0-9]/g, "-"), `${sessionId}.jsonl`)
  : null;

let entry = 0;

function record(type, message) {
  // As a chat, tool calls and their results go out as stream-json too.
  const tools = Array.isArray(message.content) && message.content.some((b) => b.type === "tool_use" || b.type === "tool_result");

  if (streaming && tools) process.stdout.write(`${JSON.stringify({ type, message, parent_tool_use_id: null, session_id: sessionId })}\n`);

  if (!transcript) return;
  mkdirSync(join(transcript, ".."), { recursive: true });
  appendFileSync(transcript, `${JSON.stringify({ type, uuid: `${sessionId}-${entry++}`, message })}\n`);
}

// Permission modes, cycled with Shift+Tab and shown below the input like Claude Code's.
const MODES = ["manual", "acceptEdits", "plan", "auto"];

const FOOTER = {
  manual: "⏸ manual mode on · ? for shortcuts",
  acceptEdits: "⏵⏵ accept edits on (shift+tab to cycle)",
  plan: "⏸ plan mode on (shift+tab to cycle)",
  auto: "⏵⏵ auto mode on (shift+tab to cycle)",
};

let mode = MODES.includes(option("--permission-mode")) ? option("--permission-mode") : "manual";
const streaming = option("--input-format") === "stream-json";

// Like Claude Code, the transcript names the model it runs.
const model = option("--model") ?? "fake-model";

// Like Claude Code, it runs the status line command after each turn, with its
// context use and the plan's rate limits, and shows what the command prints.
const statusLineCommand = JSON.parse(option("--settings") ?? "{}").statusLine?.command;
let turns = 0;

function statusLine() {
  if (!statusLineCommand) return;
  turns += 1;
  const now = Math.floor(Date.now() / 1000);

  const input = {
    session_id: sessionId,
    model: { id: model },
    context_window: { total_input_tokens: 45000 + turns * 1000, total_output_tokens: 500, context_window_size: 200000 },
    rate_limits_available: true,
    rate_limits: {
      five_hour: { used_percentage: 34.5, resets_at: now + 3600 },
      seven_day: { used_percentage: 12, resets_at: now + 3 * 86400 },
    },
  };

  const out = spawnSync("sh", ["-c", statusLineCommand], { input: JSON.stringify(input), encoding: "utf8" }).stdout?.trim();

  // Claude Code shows no status line with -p.
  if (out && !streaming) process.stdout.write(`${out}\r\n`);
}

/** In a chat, what takes the turn's Stop instead of the hook (the reply ends the turn there). */
let onStop = null;

/** Reports a hook event; like Claude Code, returns the reason when a PreToolUse hook denies the call. */
function report(event, extra = {}) {
  if (event === "Stop" && onStop) {
    onStop(extra);

    return undefined;
  }

  if (event === "Stop") statusLine();

  if (!hook) return undefined;
  const payload = { hook_event_name: event, session_id: sessionId, cwd: process.cwd(), permission_mode: mode === "manual" ? "default" : mode, ...extra };

  if (transcript) payload.transcript_path = transcript;
  const out = spawnSync("sh", ["-c", hook], { input: JSON.stringify(payload), encoding: "utf8" }).stdout ?? "";

  try {
    const decision = JSON.parse(out.trim().split("\n")[0] || "{}").hookSpecificOutput;

    if (decision?.permissionDecision === "deny") return decision.permissionDecisionReason;
  } catch {
    // Not a decision.
  }

  return undefined;
}

/** The command a permission prompt waits on, if any. */
let asking = null;

const imageTypes = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp" };
let imageCount = 0;

/** A pasted path to an image file, as Claude recognizes it. */
function pastedImage(text) {
  const path = text.trim().replace(/^(['"])(.*)\1$/, "$2");
  const type = imageTypes[path.slice(path.lastIndexOf(".") + 1).toLowerCase()];

  return type && existsSync(path) ? { path, type } : null;
}

function answer(line, images = []) {
  report("UserPromptSubmit", { prompt: line });
  // "work Edit src/a.rs | Bash cargo test": report tool steps and keep working.
  const work = /^work (.*)$/.exec(line);

  if (work) {
    for (const step of work[1].split("|")) {
      const [tool, ...rest] = step.trim().split(" ");
      const arg = rest.join(" ");
      report("PreToolUse", { tool_name: tool, tool_input: tool === "Bash" ? { command: arg } : { file_path: arg } });
    }

    return console.log("working…");
  }

  // "run <description>: <command>": a Bash tool call in the transcript, with
  // the command's real output.
  const run = /^run (.*?): (.*)$/s.exec(line);

  if (run) {
    const id = `tool-${entry}`;
    record("assistant", {
      model,
      content: [{ type: "tool_use", id, name: "Bash", input: { command: run[2], description: run[1] } }],
    });
    const result = spawnSync("sh", ["-c", run[2]], { encoding: "utf8" });
    record("user", {
      role: "user",
      content: [{ type: "tool_result", tool_use_id: id, content: result.stdout + result.stderr, is_error: result.status !== 0 }],
    });
    const reply = `ran ${run[1]}`;
    console.log(reply);
    record("assistant", { model, content: [{ type: "text", text: reply }] });

    return report("Stop", { last_assistant_message: reply });
  }

  // "question <AskUserQuestion input JSON>": Claude Code's own question tool.
  // Stithy takes it over: the hook denies it, saying the user was asked.
  const question = /^question (\{.*\})$/s.exec(line);

  if (question) {
    const input = JSON.parse(question[1]);
    const id = `tool-${entry}`;
    record("assistant", { model, content: [{ type: "tool_use", id, name: "AskUserQuestion", input }] });
    const denied = report("PreToolUse", { tool_name: "AskUserQuestion", tool_input: input });
    const reply = denied ? `Blocked: ${denied}` : "asked in the terminal";
    record("user", { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: reply, is_error: !!denied }] });
    console.log(reply);

    return report("Stop", { last_assistant_message: "Asked the user." });
  }

  // "ask <command>": a permission prompt for running it; Enter allows, Escape denies.
  const ask = /^ask (.*)$/.exec(line);

  if (ask) {
    asking = ask[1];
    report("PermissionRequest", { tool_name: "Bash", tool_input: { command: asking } });

    return console.log(`Allow ${asking}? Enter: yes, Esc: no`);
  }

  record("user", {
    role: "user",
    content: images.length
      ? [
          ...images.map((img) => ({
            type: "image",
            source: { type: "base64", media_type: img.type, data: readFileSync(img.path).toString("base64") },
          })),
          { type: "text", text: line },
        ]
      : line,
  });

  // "read <file>", "write <file> <text>", "edit <file> <old> => <new>": file
  // tools as Claude Code records them.
  const tool = (name, input, result) => {
    const id = `tool-${entry}`;
    record("assistant", { model, content: [{ type: "tool_use", id, name, input }] });
    record("user", { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: result }] });
  };

  // "tool <name> <input JSON> => <result>": any other tool call.
  const other = /^tool (\S+) (\{.*\}) => (.*)$/s.exec(line);

  if (other) tool(other[1], JSON.parse(other[2]), other[3]);
  const read = /^read (\S+)$/.exec(line);

  if (read) {
    // As Claude Code does: the whole path, wherever the agent's worktree is.
    const path = resolve(read[1]);
    const lines = readFileSync(path, "utf8").replace(/\n$/, "").split("\n");
    tool("Read", { file_path: path }, lines.map((l, i) => `${i + 1}\t${l}`).join("\n"));
  }

  const write = /^write (\S+) (.*)$/s.exec(line);
  const denied = write && report("PreToolUse", { tool_name: "Write", tool_input: { file_path: write[1], content: write[2] } });

  if (denied) {
    console.log(`Blocked: ${denied}`);
    record("assistant", { model, content: [{ type: "text", text: `Blocked: ${denied}` }] });

    return report("Stop", { last_assistant_message: `Blocked: ${denied}` });
  }

  if (write) {
    writeFileSync(write[1], `${write[2]}\n`);
    tool("Write", { file_path: write[1], content: `${write[2]}\n` }, `File created successfully at: ${write[1]}`);
  }

  const edit = /^edit (\S+) (.*) => (.*)$/s.exec(line);

  if (edit) {
    writeFileSync(edit[1], readFileSync(edit[1], "utf8").replace(edit[2], edit[3]));
    tool("Edit", { file_path: edit[1], old_string: edit[2], new_string: edit[3] }, `The file ${edit[1]} has been updated successfully.`);
  }

  // "fail <reason>": says through Stithy's report_failure tool that it couldn't, then ends its turn.
  const fail = /^fail (.*)$/s.exec(line);

  if (fail && process.env.STITHY_AGENT_URL) {
    const url = `${process.env.STITHY_AGENT_URL}/tools/report_failure`;
    const header = `x-stithy-hook-token: ${process.env.STITHY_HOOK_TOKEN ?? ""}`;
    const out = spawnSync("curl", ["-sS", "-X", "POST", "-H", "content-type: application/json", "-H", header, "--data-binary", JSON.stringify({ reason: fail[1] }), url], { encoding: "utf8" });
    tool("mcp__stithy__report_failure", { reason: fail[1] }, out.stdout || out.stderr);
    const reply = `could not: ${fail[1]}`;
    console.log(reply);
    record("assistant", { model, content: [{ type: "text", text: reply }] });

    return report("Stop", { last_assistant_message: reply });
  }

  const shown = images.length ? `${line} (${images.length} ${images.length === 1 ? "image" : "images"})` : line;
  const reply = write ? `wrote ${write[1]}` : `echo: ${shown}`;
  console.log(reply);
  record("assistant", { model, content: [{ type: "text", text: reply }] });
  report("Stop", { last_assistant_message: reply });
}

// As a chat (`-p --input-format stream-json`): Claude Code's stream-json and
// its control channel instead of a terminal, the same line commands.
if (option("--input-format") === "stream-json") await streamJson();

report("SessionStart");

console.log("Fake Claude ready.");

console.log(FOOTER[mode]);

if (firstPrompt) answer(firstPrompt);

// A small line editor in raw mode, with bracketed paste like Claude's.
let line = "";
let images = [];
const render = () => process.stdout.write(`\r\x1b[K> ${line}`);

function prompt() {
  line = "";
  images = [];
  render();
}

function settle(allowed) {
  const what = asking;
  asking = null;
  const reply = allowed ? `ran ${what}` : `did not run ${what}`;
  process.stdout.write(`\r\n${reply}\r\n`);
  report("Stop", { last_assistant_message: reply });
  prompt();
}

function submit() {
  if (asking) return settle(true);
  const text = line.replace(/\[Image #\d+\]/g, "").trim();
  const sent = images;
  process.stdout.write("\r\n");

  if (text === "exit") return quit();

  if (text === "crash") return crash();

  if (text === "fullscreen") return fullscreen();

  // "slow 5": works for 5 seconds, then ends its turn (Stop).
  const slow = /^slow (\d+)$/.exec(text);

  if (slow) {
    report("UserPromptSubmit", { prompt: text });
    process.stdout.write("working slowly…\r\n");
    setTimeout(() => {
      process.stdout.write("done\r\n");
      report("Stop", { last_assistant_message: "done" });
      prompt();
    }, Number(slow[1]) * 1000);

    return;
  }

  // Output in raw mode needs explicit carriage returns.
  const log = console.log;
  console.log = (...args) => process.stdout.write(`${args.join(" ").replaceAll("\n", "\r\n")}\r\n`);
  answer(text, sent);
  console.log = log;
  prompt();
}

// "fullscreen": like Claude Code and pi, take the whole screen and the mouse,
// and show the wheel events received.
const wheel = { up: 0, down: 0, shifted: 0 };
let full = false;

function fullscreen() {
  full = true;
  process.stdout.write("\x1b[?1049h\x1b[?1000h\x1b[?1006h");
  showWheel();
}

function showWheel() {
  process.stdout.write(`\x1b[H\x1b[2Jwheel up ${wheel.up} down ${wheel.down} shifted ${wheel.shifted}`);
}

function quit() {
  report("SessionEnd");
  process.exit(0);
}

// "crash": die like a broken agent, an error and a failing exit code, no hooks.
function crash() {
  process.stderr.write("Error: the fake agent crashed\r\n");
  process.exit(3);
}

const PASTE_START = "\x1b[200~";
const PASTE_END = "\x1b[201~";
let pasting = null;

function input(data) {
  while (data.length) {
    if (pasting !== null) {
      const end = data.indexOf(PASTE_END);

      if (end < 0) {
        pasting += data;

        return;
      }

      const text = pasting + data.slice(0, end);
      pasting = null;
      data = data.slice(end + PASTE_END.length);
      const image = pastedImage(text);

      if (image) {
        images.push(image);
        line += `[Image #${++imageCount}]`;
      } else {
        // tmux sends a paste's line breaks as Enter (CR).
        line += text.replace(/\r\n?/g, "\n");
      }

      render();
      continue;
    }

    if (data.startsWith(PASTE_START)) {
      pasting = "";
      data = data.slice(PASTE_START.length);
      continue;
    }

    const c = data[0];
    data = data.slice(1);

    if (c === "\r" || c === "\n") submit();
    else if (c === "\x1b" && data.startsWith("[Z")) {
      data = data.slice(2);
      mode = MODES[(MODES.indexOf(mode) + 1) % MODES.length];
      process.stdout.write(`\r\x1b[K${FOOTER[mode]}\r\n`);
      render();
    } else if (c === "\x1b") {
      if (asking) settle(false);
      const mouse = /^\[<(\d+);\d+;\d+[Mm]/.exec(data);

      if (mouse) {
        data = data.slice(mouse[0].length);
        const button = Number(mouse[1]);

        if (full && button >= 64) {
          if (button & 4) wheel.shifted++;
          else if (button & 1) wheel.down++;
          else wheel.up++;
          showWheel();
        }

        continue;
      }

      // Skip the rest of an escape sequence (arrow keys and the like).
      const seq = /^\[[0-9;?]*[A-Za-z~]/.exec(data);

      if (seq) data = data.slice(seq[0].length);
    } else if (c === "\x7f" || c === "\b") {
      line = line.slice(0, -1);
      render();
    } else if (c === "\x03" || c === "\x04") quit();
    else if (c >= " ") {
      line += c;
      render();
    }
  }
}

if (process.stdin.isTTY) process.stdin.setRawMode(true);

process.stdout.write("\x1b[?2004h");

process.stdin.setEncoding("utf8");

process.stdin.on("data", input);

process.stdin.on("end", quit);

prompt();

/**
 * The chat: reads stream-json lines, answers control requests (models,
 * modes, interrupts) and plays each user message as a turn. "ask <command>"
 * asks Stithy (`can_use_tool`) and runs it only when allowed; "slow N" takes
 * N seconds; "crash" dies; the rest does as in the terminal.
 */
async function streamJson() {
  const emit = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
  const waiting = new Map();
  let started = false;
  let turn = null;
  let asked = 0;
  let prompted = false;

  const control = (id, response) => emit({ type: "control_response", response: { subtype: "success", request_id: id, response } });

  const text = (reply) => {
    emit({ type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: reply } }, parent_tool_use_id: null, session_id: sessionId });
    emit({ type: "assistant", message: { model, content: [{ type: "text", text: reply }] }, parent_tool_use_id: null, session_id: sessionId });
  };

  const tool = (id, name, input) => emit({ type: "assistant", message: { model, content: [{ type: "tool_use", id, name, input }] }, parent_tool_use_id: null, session_id: sessionId });

  const toolResult = (id, content, isError = false) =>
    emit({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content, is_error: isError }] }, parent_tool_use_id: null, session_id: sessionId });

  const end = (reply, extra = {}) => {
    if (reply) text(reply);
    record("assistant", { model, content: [{ type: "text", text: reply ?? "" }] });
    report("Stop", { last_assistant_message: reply ?? "" });
    emit({ type: "result", subtype: "success", is_error: false, stop_reason: "end_turn", result: reply ?? "", session_id: sessionId, ...extra });
    turn = null;
  };

  /** Asks Stithy about a tool; resolves with its decision (`behavior`, `updatedInput`), or null when cancelled. */
  const decide = (name, input, toolUseId) =>
    new Promise((resolve) => {
      const id = `ask-${++asked}`;
      waiting.set(id, resolve);
      emit({ type: "control_request", request_id: id, request: { subtype: "can_use_tool", tool_name: name, input, tool_use_id: toolUseId } });
    });

  /** Whether the tool may run. */
  const ask = async (name, input, toolUseId) => (await decide(name, input, toolUseId))?.behavior === "allow";

  const play = async (line, images) => {
    if (!started) {
      started = true;
      emit({ type: "system", subtype: "init", session_id: sessionId, model, permissionMode: mode === "manual" ? "default" : mode, cwd: process.cwd() });
    }

    turn = { cancelled: false };

    if (line === "crash") {
      process.stderr.write("Error: the fake agent crashed\n");
      process.exit(3);
    }

    const slow = /^slow (\d+)$/.exec(line);

    if (slow) {
      report("UserPromptSubmit", { prompt: line });
      const mine = turn;
      await new Promise((resolve) => setTimeout(resolve, Number(slow[1]) * 1000));

      if (mine.cancelled) return;

      return end("done");
    }

    // "question <AskUserQuestion input JSON>": a task's agent is asked on
    // the task (the hook turns the tool down); otherwise Stithy asks the
    // person and the answers come back in the tool's input.
    const question = /^question (\{.*\})$/s.exec(line);

    if (question) {
      report("UserPromptSubmit", { prompt: line });
      const input = JSON.parse(question[1]);
      const id = `tool-${entry++}`;
      tool(id, "AskUserQuestion", input);
      const denied = report("PreToolUse", { tool_name: "AskUserQuestion", tool_input: input });

      if (denied) {
        toolResult(id, `Blocked: ${denied}`, true);

        return end("Asked the user.");
      }

      const mine = turn;
      const decision = await decide("AskUserQuestion", input, id);

      if (mine.cancelled) return;

      if (decision?.behavior !== "allow") {
        toolResult(id, "The user didn't answer.", true);

        return end("no answers");
      }

      const said = Object.entries(decision.updatedInput?.answers ?? {})
        .map(([q, a]) => `${q} → ${a}`)
        .join("; ");

      toolResult(id, `User has answered your questions: ${said}`);

      return end(`answers: ${said}`);
    }

    const askFor = /^ask (.*)$/.exec(line);

    if (askFor) {
      report("UserPromptSubmit", { prompt: line });
      const id = `tool-${entry++}`;
      const input = { command: askFor[1] };
      tool(id, "Bash", input);
      const mine = turn;
      const allowed = await ask("Bash", input, id);

      if (mine.cancelled) return;

      if (allowed) spawnSync("sh", ["-c", askFor[1]]);
      toolResult(id, allowed ? "(Bash completed with no output)" : "The user turned this down.", !allowed);

      return end(allowed ? `ran ${askFor[1]}` : `did not run ${askFor[1]}`);
    }

    // The terminal's answer, its output taken as the reply.
    const said = [];
    const log = console.log;
    console.log = (...args) => said.push(args.join(" "));

    try {
      let last = null;

      // The terminal's Stop ends the turn here; without one ("work …") the turn goes on.
      onStop = (extra) => {
        last = extra.last_assistant_message ?? "";
      };

      answer(line, images);
      onStop = null;
      console.log = log;

      if (last === null) {
        // "work …" goes on until a test says it's done: `finish/<Stithy session id>` in the config dir.
        said.forEach(text);
        const done = join(configDir, "finish", process.env.STITHY_SESSION_ID ?? "none");
        const mine = turn;

        const wait = setInterval(() => {
          if (mine.cancelled) return clearInterval(wait);

          if (!existsSync(done)) return;
          clearInterval(wait);
          rmSync(done);
          end("done");
        }, 200);
      } else end(last || said.join("\n"));
    } finally {
      onStop = null;
      console.log = log;
    }
  };

  const lines = (await import("node:readline")).createInterface({ input: process.stdin });

  for await (const raw of lines) {
    let message;

    try {
      message = JSON.parse(raw);
    } catch {
      continue;
    }

    if (message.type === "control_request") {
      const request = message.request ?? {};

      if (request.subtype === "initialize") {
        control(message.request_id, {
          models: [
            { value: "default", displayName: "Default (recommended)", supportedEffortLevels: ["low", "medium", "high"] },
            { value: "fake-model", displayName: "Fake model", supportedEffortLevels: ["low", "medium", "high"] },
          ],
          current_permission_mode: mode === "manual" ? "default" : mode,
        });
      } else if (request.subtype === "set_permission_mode") {
        mode = request.mode === "default" ? "manual" : request.mode;
        control(message.request_id, { mode: request.mode });
      } else if (request.subtype === "interrupt") {
        if (turn) {
          turn.cancelled = true;

          for (const resolve of waiting.values()) resolve(null);
          waiting.clear();
          emit({ type: "result", subtype: "error_during_execution", is_error: true, result: "", session_id: sessionId });
          turn = null;
        }

        control(message.request_id, {});
      } else control(message.request_id, {});
    } else if (message.type === "control_response") {
      const resolve = waiting.get(message.response?.request_id);
      waiting.delete(message.response?.request_id);
      resolve?.(message.response?.response ?? null);
    } else if (message.type === "user") {
      const content = message.message?.content;
      const blocks = Array.isArray(content) ? content : [{ type: "text", text: String(content ?? "") }];
      // Stithy's instructions come as text blocks before the prompt.
      const texts = blocks.filter((b) => b.type === "text").map((b) => b.text);
      const line = (texts.at(-1) ?? "").trim();

      if (!prompted) {
        prompted = true;
        launched({ instructions: texts.slice(0, -1).join("\n\n"), prompt: line });
      }

      // Images come inline; the terminal's answer reads them from files.
      const { tmpdir } = await import("node:os");

      const images = blocks
        .filter((b) => b.type === "image")
        .map((b, i) => {
          const type = b.source?.media_type ?? "image/png";
          const path = join(tmpdir(), `fake-claude-${process.pid}-${Date.now()}-${i}.${type.split("/")[1] ?? "png"}`);
          writeFileSync(path, Buffer.from(b.source?.data ?? "", "base64"));

          return { path, type };
        });

      play(line, images);
    }
  }

  report("SessionEnd");
  process.exit(0);
}
