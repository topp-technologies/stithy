// The website: the home page (src/pages/index.astro) and, under /docs, the
// user docs of ../docs (scripts/sync-docs.mjs makes the pages).
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";

import { groups, pages, REPO } from "./pages.mjs";

const slug = (file) => (file === "README.md" ? "docs" : `docs/${file.replace(/\.md$/, "")}`);

export default defineConfig({
  site: "https://stithy.topp.cc",
  // The dev server is also the preview others look at: without Astro's toolbar over the page.
  devToolbar: { enabled: false },
  integrations: [
    starlight({
      title: "Stithy",
      description: "A web control plane for terminal coding agents, on your own server.",
      logo: { src: "./src/assets/mark.svg", alt: "" },
      favicon: "/favicon.svg",
      social: [{ icon: "github", label: "GitHub", href: REPO }],
      customCss: ["@fontsource-variable/space-grotesk", "@fontsource-variable/jetbrains-mono", "./src/styles/docs.css"],
      sidebar: [
        ...groups.map((label) => ({
          label,
          items: pages.filter((p) => p.group === label).map((p) => (p.label ? { label: p.label, slug: slug(p.file) } : slug(p.file))),
        })),
      ],
      // Code readable on the dark background: strings, punctuation and comments included.
      expressiveCode: { themes: ["github-dark-default"] },
      components: {
        SiteTitle: "./src/components/SiteTitle.astro",
        ThemeSelect: "./src/components/ThemeSelect.astro",
        // The website's top bar and links, so the docs aren't a site of their own.
        Header: "./src/components/Header.astro",
        MobileMenuFooter: "./src/components/MobileMenuFooter.astro",
        MobileMenuToggle: "./src/components/MobileMenuToggle.astro",
      },
      lastUpdated: false,
    }),
  ],
});
