import { expect } from "@playwright/test";

import type { Api } from "./fixtures";

/**
 * The demo agent without a terminal (`stithyd acp-demo-agent`, the harness
 * `demo-acp`) is in Stithy's catalog but not installed by default: the specs
 * that run it install it first, allowed all it asks, and wait until it runs
 * (another spec may be installing it at the same moment).
 */
export async function demoAcp(api: Api) {
  const installed = async () => (await api.call<{ manifest: { id: string } }[]>("GET", "/plugins")).some((p) => p.manifest.id === "harness-demo-acp");

  if (!(await installed())) {
    try {
      await api.call("POST", "/marketplace/install", { catalog: "stithy", id: "harness-demo-acp", allow: true });
    } catch (e) {
      if (!(await installed())) throw e;
    }
  }

  await expect.poll(async () => (await api.call<{ id: string }[]>("GET", "/harness-catalog")).some((h) => h.id === "demo-acp"), { timeout: 20_000 }).toBe(true);
}
