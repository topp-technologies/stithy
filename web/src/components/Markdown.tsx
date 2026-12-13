import { useParams, useRouter } from "@tanstack/react-router";

import { usePluginViews } from "../views";
import { MarkdownView, type TextLink } from "./MarkdownView";

/**
 * Renders Markdown safely (no raw HTML). Inside a project, words a plugin's
 * page names as its links (knowledge's "K8") lead to that page, and a
 * page's address an agent wrote out (/marketplace/develop/…) to that page.
 */
export function Markdown({ children, className }: { children: string; className?: string }) {
  const projectId = useParams({ strict: false }).projectId;
  const router = useRouter();
  const pages = usePluginViews(projectId, "page");

  const links: TextLink[] = [
    ...pages.flatMap((v) => (v.view.links && projectId ? [{ pattern: v.view.links, href: (words: string) => `/p/${projectId}/views/${v.plugin}/${v.view.id}?at=${encodeURIComponent(words)}` }] : [])),
    appPaths,
  ];

  return (
    <MarkdownView className={className} links={links} go={(href) => void router.navigate({ href })}>
      {children}
    </MarkdownView>
  );
}

/** A page's address in the app, written out in text. */
const appPaths: TextLink = { pattern: String.raw`(?<![\w./:])/(?:p|marketplace|settings|apps)/[\w\-/]*[\w\-]`, href: (path: string) => path };
