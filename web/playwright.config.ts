import { defineConfig, devices } from "@playwright/test";

// Browser tests against a real stithyd (see e2e/global-setup.ts).
// On NixOS, point PLAYWRIGHT_CHROMIUM_EXECUTABLE at a chromium from nixpkgs
// or use the devenv shell, which sets PLAYWRIGHT_BROWSERS_PATH.
const executablePath = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE || undefined;

export default defineConfig({
  testDir: "e2e",
  // Real harnesses spend tokens: see playwright.real.config.ts. A team's
  // tests need a server where several people sign in: playwright.team.config.ts.
  testIgnore: ["real/**", "team/**"],
  outputDir: "e2e-results/output",
  globalSetup: "./e2e/global-setup.ts",
  fullyParallel: true,
  workers: process.env.CI ? 2 : 3,
  forbidOnly: !!process.env.CI,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  reporter: [["list"], ["html", { outputFolder: "e2e-results/report", open: "never" }]],
  use: {
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    launchOptions: { executablePath },
  },
  projects: [
    {
      name: "desktop",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1600, height: 950 } },
    },
    {
      name: "phone",
      use: { ...devices["Pixel 7"], viewport: { width: 390, height: 844 } },
    },
  ],
});
