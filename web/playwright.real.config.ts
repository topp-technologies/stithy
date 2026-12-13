import { execFileSync } from "node:child_process";

import { defineConfig, devices } from "@playwright/test";

import base from "./playwright.config";

// Tests with the real Claude Code and pi (`pnpm e2e:real`). They spend
// tokens, so they run only on request, one at a time, on desktop:
//
//   CLAUDE_CODE_OAUTH_TOKEN (from `claude setup-token`) or ANTHROPIC_API_KEY
//     for Claude Code, with the cheapest model.
//   OPENROUTER_API_KEY for pi with a free model; taken from pi's own login
//     (`pi auth print-api-key --provider openrouter`) when not set.
//   Oh My Pi uses its own login (`omp login`, ~/.omp), with Claude Haiku
//     (STITHY_E2E_OMP_MODEL to change it).
//
// A test without its credentials is skipped. Everything the agents write
// stays in the run's temporary folder, which is removed afterwards.
process.env.STITHY_E2E_REAL = "1";

if (!process.env.OPENROUTER_API_KEY) {
  try {
    const key = execFileSync("pi", ["auth", "print-api-key", "--provider", "openrouter"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();

    if (key) process.env.OPENROUTER_API_KEY = key;
  } catch {
    // No pi, or no OpenRouter login: the pi test is skipped.
  }
}

export default defineConfig({
  ...base,
  testIgnore: undefined,
  testMatch: "real/**/*.spec.ts",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 15 * 60_000,
  expect: { timeout: 30_000 },
  projects: [
    {
      name: "desktop",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1600, height: 950 } },
    },
  ],
});
