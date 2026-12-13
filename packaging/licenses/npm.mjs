// The licenses of the npm packages the web UI's bundle is built from, grouped
// by license text: `pnpm -C web licenses list --prod --json` on stdin.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const byLicense = JSON.parse(readFileSync(0, "utf8"));
const groups = new Map();

for (const packages of Object.values(byLicense)) {
  for (const p of packages) {
    for (const [i, version] of p.versions.entries()) {
      const dir = p.paths[i] ?? p.paths[0];
      const file = readdirSync(dir).find((f) => /^(licen[cs]e|copying|ofl)/i.test(f));
      const text = file ? readFileSync(join(dir, file), "utf8").trim() : `${p.license} (the package has no license file; see ${p.homepage ?? "its repository"})`;
      const group = groups.get(text) ?? { license: p.license, users: [] };
      group.users.push(`${p.name} ${version}${p.homepage ? ` (${p.homepage})` : ""}`);
      groups.set(text, group);
    }
  }
}

const sorted = [...groups.entries()].sort(([, a], [, b]) => a.license.localeCompare(b.license) || a.users[0].localeCompare(b.users[0]));

for (const [text, { license, users }] of sorted) {
  process.stdout.write(`\n--------------------------------------------------------------------------------\n${license}, used by:\n${users.sort().map((u) => `  ${u}\n`).join("")}\n${text}\n`);
}
