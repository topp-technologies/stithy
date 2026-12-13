import { MarkdownView } from "../../components/MarkdownView";
import { frame } from "../frame";

/** An entry's text: "K8" links to that entry (of `projectId`, or the frame's project), links within Stithy open there. */
export function EntryText({ children, className, projectId }: { children: string; className?: string; projectId?: string }) {
  const project = projectId ?? frame().project ?? "";
  const links = [{ pattern: "\\bK\\d{1,6}\\b", href: (words: string) => `/p/${project}/views/knowledge/entries?at=${words}` }];

  return (
    <MarkdownView className={className} links={links} go={(href) => void frame().go(href)}>
      {children}
    </MarkdownView>
  );
}
