import { defineConfig } from "@playwright/test";

// The website's screenshots and recordings (media/*.ts), made from the real
// app: a daemon of its own, like the browser tests (e2e/global-setup.ts), and
// the tutorial's example project with its demo agent, so no model is needed.
// `pnpm -C web media` (after building stithyd and the web UI) writes them to
// site/public/media; `media/README.md` says what each one shows.
const executablePath = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE || undefined;

export default defineConfig({
  testDir: "media",
  outputDir: "e2e-results/media",
  globalSetup: "./e2e/global-setup.ts",
  // One scene at a time: they share the daemon, and the recordings their timing.
  workers: 1,
  timeout: 300_000,
  expect: { timeout: 30_000 },
  reporter: [["list"]],
  use: {
    launchOptions: { executablePath },
    colorScheme: "dark",
  },
});
