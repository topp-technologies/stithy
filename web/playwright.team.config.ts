import { defineConfig } from "@playwright/test";

import base from "./playwright.config";

// What a team sees (`pnpm e2e:team`, part of `pnpm e2e`): a daemon of its own
// where a second person signs in from the start, so the solo tests' server
// stays one person's.
process.env.STITHY_E2E_TEAM = "1";

export default defineConfig({
  ...base,
  testIgnore: undefined,
  testMatch: "team/**/*.spec.ts",
});
