/** The admin the global setup creates. */
export const ADMIN = { username: "admin", password: "correct horse battery" };

/** The second person on a team's server (playwright.team.config.ts). */
export const TEAMMATE = { username: "teammate", password: "teammates password" };

/** Set by the global setup, read in the workers. */
export function e2eEnv(name: "URL" | "STORAGE" | "PROJECTS" | "TMUX_SOCKET"): string {
  const value = process.env[`STITHY_E2E_${name}`];

  if (!value) throw new Error(`STITHY_E2E_${name} is not set; run the tests through playwright.config.ts`);

  return value;
}
