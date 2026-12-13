import { createServer } from "node:http";
import { fields, list, text as asText, type JsonObject, type Raw } from "../src/parse";
import { serverPort } from "./net";

/**
 * A stand-in for an OpenAI-compatible model, so tests run real pi without
 * tokens. The latest prompt says what to do:
 *
 *   write <path> <text>   calls pi's write tool
 *   run <command>         calls pi's bash tool
 *   cut off               stops mid-answer, as at the output limit
 *   usage limit           refuses with a 429, as OpenRouter's free models
 *                         do once their day's requests are used: the
 *                         reset an hour later, in the error's body
 *   anything else         answers "ok"
 *
 * After a tool call it answers with the tool's result, and whether it was
 * told about plan mode ("plan mode note: yes").
 */
export async function startFakeModel(): Promise<{ url: string; close: () => Promise<void> }> {
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => (body += chunk));
    req.on("end", () => {
      if (req.method !== "POST" || !req.url?.endsWith("/chat/completions")) {
        res.writeHead(404).end();

        return;
      }

      const request = JSON.parse(body);
      const messages: { role: string; content: Raw }[] = request.messages ?? [];

      const chunk = (delta: JsonObject, finish: string | null = null) =>
        res.write(
          `data: ${JSON.stringify({ id: "fake", object: "chat.completion.chunk", model: "fake", choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`,
        );

      const last = messages[messages.length - 1];

      // omp puts <system-reminder>s (date, working directory, plan mode) around the user's words,
      // and may send them as messages of their own.
      const words = (m: { content: Raw }) =>
        text(m.content)
          .replace(/<system-reminder>[\s\S]*?<\/system-reminder>/g, "")
          .trim();

      // omp's plan mode adds its context as a message of its own, tagged (<critical>…).
      const prompt = [...messages]
        .reverse()
        .find((m) => m.role === "user" && words(m) !== "" && !/^(\[Stithy|<[a-z-]+>)/.test(words(m)));

      // A chat sends Stithy's instructions before the prompt, which omp joins into one text: the prompt is its last paragraph.
      const whole = prompt ? words(prompt) : "";
      const said = /(?:^|\n\n)((?:run|write) [\s\S]+)$/.exec(whole)?.[1] ?? whole;

      if (said === "usage limit") {
        const reset = String(Date.now() + 3_600_000);
        const error = { message: "Rate limit exceeded: free-models-per-day.", code: 429, metadata: { headers: { "X-RateLimit-Limit": "50", "X-RateLimit-Remaining": "0", "X-RateLimit-Reset": reset } } };
        res.writeHead(429, { "content-type": "application/json" }).end(JSON.stringify({ error }));

        return;
      }

      res.writeHead(200, { "content-type": "text/event-stream" });
      const write = /^write (\S+) (.+)$/s.exec(said);
      const run = /^run (.+)$/s.exec(said);

      if (last?.role !== "tool" && (write || run)) {
        // omp's tools also want the call's intent ("i").
        const tools: { function?: { name?: string; parameters?: { properties?: object } } }[] = request.tools ?? [];

        const withIntent = (name: string, args: JsonObject) => {
          const props = tools.find((t) => t.function?.name === name)?.function?.parameters?.properties ?? {};

          return JSON.stringify("i" in props ? { ...args, i: `fake ${name}` } : args);
        };

        const call = write
          ? { name: "write", arguments: withIntent("write", { path: write[1] ?? "", content: write[2] ?? "" }) }
          : { name: "bash", arguments: withIntent("bash", { command: run?.[1] ?? "" }) };

        chunk({ role: "assistant", tool_calls: [{ index: 0, id: `call_${Date.now()}`, type: "function", function: call }] });
        chunk({}, "tool_calls");
      } else if (last?.role !== "tool" && said === "cut off") {
        chunk({ role: "assistant", content: "Let me think about whether the export should" });
        chunk({}, "length");
      } else {
        const note = messages.some((m) => text(m.content).startsWith("[Stithy: plan mode]")) ? "yes" : "no";
        const answer = last?.role === "tool" ? `Tool said: ${text(last.content)} (plan mode note: ${note})` : "ok";
        chunk({ role: "assistant", content: answer });
        chunk({}, "stop");
      }

      // Usage, as OpenAI-compatible servers send it last.
      res.write(`data: ${JSON.stringify({ id: "fake", object: "chat.completion.chunk", model: "fake", choices: [], usage: { prompt_tokens: 1200, completion_tokens: 20, total_tokens: 1220 } })}\n\n`);
      res.end("data: [DONE]\n\n");
    });
  });

  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const port = serverPort(server);

  return {
    url: `http://127.0.0.1:${port}/v1`,
    close: () => new Promise((done) => server.close(() => done())),
  };
}

/** A message's text: a string, or the text of its parts. */
function text(content: Raw): string {
  return asText(content) ?? (list(content) ?? []).map((c) => asText(fields(c)?.text) ?? "").join("\n");
}
