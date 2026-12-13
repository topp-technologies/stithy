/**
 * Syntax colouring for the file browser, loaded on first use so highlight.js
 * stays out of the main bundle. Picks the language from the file name.
 */
import type { HLJSApi } from "highlight.js";

const byExtension = new Map(Object.entries({
  rs: "rust", ts: "typescript", tsx: "typescript", js: "javascript", jsx: "javascript", mjs: "javascript", cjs: "javascript",
  py: "python", go: "go", java: "java", kt: "kotlin", c: "c", h: "c", cpp: "cpp", hpp: "cpp", cs: "csharp", rb: "ruby",
  php: "php", swift: "swift", json: "json", toml: "ini", ini: "ini", yaml: "yaml", yml: "yaml", md: "markdown",
  css: "css", scss: "scss", html: "xml", xml: "xml", svg: "xml", sql: "sql", sh: "bash", bash: "bash", zsh: "bash",
  nix: "nix", lua: "lua", diff: "diff", patch: "diff", dockerfile: "dockerfile", makefile: "makefile",
}));

export function languageOf(path: string): string | null {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();

  if (name === "dockerfile" || name === "makefile") return name;
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";

  return byExtension.get(ext) ?? null;
}

/** Highlighted as another language, but called by their own name (in the file header, in a code fence). */
const ownNames = new Map(Object.entries({ toml: "toml", tsx: "tsx", jsx: "jsx" }));

/** The language's name to show: "toml" for a TOML file, though it is coloured as INI. */
export function languageName(path: string): string | null {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";

  return ownNames.get(ext) ?? languageOf(path);
}

let api: Promise<HLJSApi> | null = null;

function load() {
  api ??= import("highlight.js/lib/common").then((m) => m.default);

  return api;
}

/** HTML with highlight.js's spans (it escapes the text), or null for unknown languages. */
export async function highlight(code: string, path: string): Promise<string | null> {
  const language = languageOf(path);

  if (!language) return null;
  const hljs = await load();

  if (!hljs.getLanguage(language)) return null;

  return hljs.highlight(code, { language, ignoreIllegals: true }).value;
}

/**
 * Highlighted code split into lines, each line's HTML complete on its own:
 * spans that run across line breaks (block comments, long strings) are closed
 * at the end of a line and reopened on the next. Null for unknown languages.
 */
export async function highlightLines(code: string, path: string): Promise<string[] | null> {
  const html = await highlight(code, path);

  return html === null ? null : splitLines(html);
}

function splitLines(html: string): string[] {
  const lines: string[] = [];
  const open: string[] = [];
  let line = "";

  for (const part of html.split(/(<span[^>]*>|<\/span>|\n)/)) {
    if (part === "\n") {
      lines.push(line + "</span>".repeat(open.length));
      line = open.join("");
    } else {
      if (part.startsWith("<span")) open.push(part);
      else if (part === "</span>") open.pop();
      line += part;
    }
  }

  lines.push(line);

  return lines;
}
