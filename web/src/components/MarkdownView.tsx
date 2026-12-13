import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import type { AnchorHTMLAttributes } from "react";

/** A Markdown tree node, as far as the links need one. */
type MdNode = { type: string; value?: string; url?: string; children?: MdNode[] };

/** Words that link to a page of a plugin: "K8" to that knowledge entry. */
export interface TextLink {
  /** What the words look like, as a regular expression without flags. */
  pattern: string;
  /** Where they lead, with the words themselves. */
  href: (words: string) => string;
}

/** Turns words a link pattern matches (not in code or a link) into links. */
function textLinks(links: TextLink[]) {
  const compiled = links.flatMap((l) => {
    try {
      return [{ re: new RegExp(l.pattern, "g"), href: l.href }];
    } catch {
      return [];
    }
  });

  const split = (text: string): MdNode[] => {
    // The first pattern that matches anywhere in the text wins for it.
    const link = compiled.find((c) => {
      c.re.lastIndex = 0;

      return c.re.test(text);
    });

    if (!link) return [{ type: "text", value: text }];

    const out: MdNode[] = [];
    let last = 0;

    link.re.lastIndex = 0;

    for (const m of text.matchAll(link.re)) {
      const at = m.index;

      if (!m[0]) continue;

      if (at > last) out.push({ type: "text", value: text.slice(last, at) });
      out.push({ type: "link", url: link.href(m[0]), children: [{ type: "text", value: m[0] }] });
      last = at + m[0].length;
    }

    if (last < text.length) out.push({ type: "text", value: text.slice(last) });

    return out;
  };

  const walk = (node: MdNode) => {
    if (!node.children || node.type === "link" || node.type === "linkReference") return;
    node.children = node.children.flatMap((child) => {
      if (child.type === "text" && child.value) return split(child.value);

      walk(child);

      return [child];
    });
  };

  return () => (tree: MdNode) => walk(tree);
}

/** Renders Markdown safely (no raw HTML): links within Stithy go through `go`, others open in a new tab. */
export function MarkdownView({ children, className, links = [], go }: { children: string; className?: string; links?: TextLink[]; go: (href: string) => void }) {
  const plugins = links.length ? [remarkGfm, textLinks(links)] : [remarkGfm];

  const a = ({ href, children: text }: AnchorHTMLAttributes<HTMLAnchorElement>) =>
    href?.startsWith("/") ? (
      <a
        href={href}
        onClick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey) return;
          e.preventDefault();
          go(href);
        }}
      >
        {text}
      </a>
    ) : (
      <a href={href} target="_blank" rel="noreferrer">
        {text}
      </a>
    );

  return (
    <div className={`md ${className ?? ""}`}>
      <ReactMarkdown remarkPlugins={plugins} components={{ a }}>
        {children}
      </ReactMarkdown>
    </div>
  );
}
