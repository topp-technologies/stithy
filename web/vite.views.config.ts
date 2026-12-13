// Views of plugins that come with Stithy, built from its own web code: each
// is one classic script and one stylesheet (a plugin's frame has an opaque
// origin, so module scripts and fonts from elsewhere wouldn't load), with
// its page and the list of its files, under dist/plugin-views/<plugin>/.
// The daemon puts them in place of the plugin's views when it starts.

import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const src = fileURLToPath(new URL("./src", import.meta.url));
const plugin = process.env.STITHY_VIEWS_OF ?? "knowledge";

// A build's own plugins' views name their entry.
const entry = process.env.STITHY_VIEWS_ENTRY ?? `${src}/plugins/${plugin}/main.tsx`;
const out = `${process.env.STITHY_WEB_OUT ?? fileURLToPath(new URL("./dist", import.meta.url))}/plugin-views/${plugin}`;

const PAGE = `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <link rel="stylesheet" href="app.css" />
  </head>
  <body>
    <div id="root"></div>
    <script src="/plugin-sdk/stithy.js"></script>
    <script src="app.js"></script>
  </body>
</html>
`;

/** The page, and the files Stithy is to put in place. */
function page(): Plugin {
  return {
    name: "stithy-plugin-view-page",
    writeBundle(_options, bundle) {
      writeFileSync(`${out}/index.html`, PAGE);
      writeFileSync(`${out}/files.json`, JSON.stringify(["index.html", ...Object.keys(bundle).filter((f) => !f.endsWith(".map"))]));
    },
  };
}

export default defineConfig({
  plugins: [react(), tailwindcss(), page()],
  // The app's icons and service worker are the page's, not a frame's.
  publicDir: false,
  resolve: {
    alias: {
      "@/": `${src}/`,
    },
  },
  define: { "process.env.NODE_ENV": JSON.stringify("production") },
  build: {
    outDir: out,
    emptyOutDir: true,
    // Fonts in the stylesheet: a frame can't load them from elsewhere.
    assetsInlineLimit: 100_000_000,
    cssCodeSplit: false,
    lib: { entry, formats: ["iife"], name: "StithyView", fileName: () => "app.js", cssFileName: "app" },
  },
});
