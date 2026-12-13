// Turns the user docs in ../docs into Starlight pages under src/content/docs/docs/
// (generated, not checked in): the first "# Heading" becomes the title, links
// between the docs point to their pages, links to anything else in the
// repository (AGENTS.md, the code) to GitHub, and "Edit this page" to the
// file in docs/.

import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, watch, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { pages, REPO } from "../pages.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const docs = join(here, "../../docs");
const out = join(here, "../src/content/docs/docs");
// The docs' diagrams (docs/diagrams/*.svg), served beside the pages.
const diagrams = join(here, "../public/docs/diagrams");
const published = new Set(pages.map((p) => p.file));

// Written in place, never the folder removed and made again: a running dev
// server loses the pages it watches when their folder goes away.
mkdirSync(out, { recursive: true });

const written = new Set();

/** A link target in a doc, as it should read on the site. */
function target(href) {
  if (/^[a-z]+:/i.test(href) || href.startsWith("#")) return href;

  const [path, anchor] = href.split("#");
  const hash = anchor ? `#${anchor}` : "";
  const file = path.replace(/^\.\//, "");

  if (/^diagrams\/[\w-]+\.svg$/.test(file)) return `/docs/${file}`;
  if (published.has(file)) return `/docs/${file === "README.md" ? "" : `${file.replace(/\.md$/, "")}/`}${hash}`;

  // Anything else in the repository: on GitHub, relative to docs/.
  const resolved = join("docs", file).replace(/\\/g, "/");

  return `${REPO}/blob/main/${resolved}${hash}`;
}

// The page's description for search results: its first paragraph as plain
// text, cut after the sentence that passes 120 characters (pages.mjs
// may give one instead).
function firstParagraph(body) {
  const para = body
    .split(/\n{2,}/)
    .map((p) => p.trim())
    .find((p) => p && !/^(#|[-*|>]|\d+\.|```|<)/.test(p));

  if (!para) return null;

  const plain = para
    .replace(/\s+/g, " ")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[*_`]/g, "");
  const end = plain.slice(120).search(/\.(\s|$)/);

  return (end < 0 ? plain : plain.slice(0, 120 + end + 1)).replace(/:$/, ".");
}

function sync() {
  for (const page of pages) {
    const source = readFileSync(join(docs, page.file), "utf8");
    const heading = /^# (.+)\n+/.exec(source);

    if (!heading) throw new Error(`docs/${page.file} has no "# Title" on its first line`);

    const body = source
      .slice(heading[0].length)
      // Notes for contributors stay in the repository: <!-- not on the site --> … <!-- /not on the site -->.
      .replace(/<!-- not on the site -->[\s\S]*?<!-- \/not on the site -->\n?/g, "")
      .replace(/\]\(([^)\s]+)\)/g, (_, href) => `](${target(href)})`);


    const frontmatter = [
      "---",
      `title: ${JSON.stringify(page.title ?? heading[1])}`,
      `description: ${JSON.stringify(page.description ?? firstParagraph(body) ?? "")}`,
      `editUrl: ${JSON.stringify(`${REPO}/edit/main/docs/${page.file}`)}`,
      `sidebar: { order: ${pages.indexOf(page)} }`,
      "---",
      "",
    ]
      .filter((l) => l !== null)
      .join("\n");

    const name = page.file === "README.md" ? "index.md" : page.file;
    const file = join(out, name);
    const output = frontmatter + body;

    written.add(name);

    if (!existsSync(file) || readFileSync(file, "utf8") !== output) writeFileSync(file, output);
  }

  // The diagrams, always in their dark colors: the site has only a dark theme,
  // while each SVG follows the reader's color scheme (as on GitHub).
  mkdirSync(diagrams, { recursive: true });

  const svgs = new Set(readdirSync(join(docs, "diagrams")).filter((f) => f.endsWith(".svg")));

  for (const name of svgs) {
    const svg = readFileSync(join(docs, "diagrams", name), "utf8").replaceAll("@media screen and (prefers-color-scheme:dark)", "@media screen");
    const file = join(diagrams, name);

    if (!existsSync(file) || readFileSync(file, "utf8") !== svg) writeFileSync(file, svg);
  }

  for (const name of readdirSync(diagrams)) if (!svgs.has(name)) rmSync(join(diagrams, name));

  // Pages no longer published.
  for (const name of readdirSync(out)) if (!written.has(name)) rmSync(join(out, name));

  console.log(`docs: ${pages.length} pages from docs/`);
}

sync();

// `--watch` (the dev server): again whenever a doc or a diagram changes.
if (process.argv.includes("--watch")) {
  let timer;

  watch(docs, { recursive: true }, () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      try {
        sync();
      } catch (e) {
        console.error(String(e));
      }
    }, 200);
  });
}

