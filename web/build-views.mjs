// Builds the views of the plugins that come with Stithy: each
// `src/plugins/<id>/main.tsx`, and those of the folders given as arguments
// (a build's own), with vite.views.config.ts. STITHY_WEB_OUT
// says where, as for the app.

import { execFileSync } from "node:child_process";
import { existsSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const web = fileURLToPath(new URL(".", import.meta.url));
const vite = join(web, "node_modules", ".bin", "vite");
const dirs = [join(web, "src", "plugins"), ...process.argv.slice(2).map((d) => resolve(d))];

for (const dir of dirs) {
  for (const id of readdirSync(dir).sort()) {
    const entry = join(dir, id, "main.tsx");

    if (!existsSync(entry)) continue;

    execFileSync(vite, ["build", "--logLevel", "warn", "-c", "vite.views.config.ts"], { cwd: web, stdio: "inherit", env: { ...process.env, STITHY_VIEWS_OF: id, STITHY_VIEWS_ENTRY: entry } });
  }
}
