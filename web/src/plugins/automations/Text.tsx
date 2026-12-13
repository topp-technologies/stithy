import { MarkdownView } from "../../components/MarkdownView";
import { frame } from "../frame";

/** Markdown in the frame: links within Stithy open there, and words the project's plugin pages lead to ("K8") are links to them. */
export function Text({ children, className }: { children: string; className?: string }) {
  const links = frame().links.map((l) => ({ pattern: l.pattern, href: (words: string) => `${l.page}?at=${encodeURIComponent(words)}` }));

  return (
    <MarkdownView className={className} links={links} go={(href) => void frame().go(href)}>
      {children}
    </MarkdownView>
  );
}
