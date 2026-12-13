import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { test as base, expect, type APIRequestContext, type APIResponse, type FrameLocator, type Locator, type Page } from "@playwright/test";

import { fields, text, type JsonObject } from "../src/parse";

import { e2eEnv } from "./env";
import { makeRepo } from "./repos";

const screenshotDir = join(dirname(fileURLToPath(import.meta.url)), "../e2e-results/screenshots");

/** What Playwright sends as a request's JSON body. */
export type RequestBody = NonNullable<Parameters<APIRequestContext["fetch"]>[1]>["data"];

/** JSON API calls as the logged-in user, with the CSRF header. */
export class Api {
  private csrf: string | null = null;

  constructor(private readonly request: APIRequestContext) {}

  async call<T = null>(method: string, path: string, body?: RequestBody): Promise<T> {
    this.csrf ??= text(fields(await (await this.request.get("/api/auth/me")).json())?.csrf_token) ?? "";

    const response = await this.request.fetch(`/api${path}`, {
      method,
      headers: { "x-csrf-token": this.csrf },
      data: body,
    });

    const answer = await response.text();

    if (!response.ok()) throw new Error(`${method} ${path}: ${response.status()} ${answer}`);

    // SAFETY: the endpoint's answer; T is the type the test expects of it, as the app's bindings say.
    return (answer ? JSON.parse(answer) : null) as T;
  }

  /** A workflow built from these blocks (not saved); with none, the simple kanban. */
  compose<T = JsonObject>(...blocks: WorkflowBlockName[]): Promise<T> {
    const has = (b: WorkflowBlockName) => blocks.includes(b);

    return this.call<T>("POST", "/workflow-compose", {
      plan: has("plan") ? "plan" : "none",
      review: has("ai_review") ? "ai" : has("review") ? "yours" : "none",
      finish: has("pull_request") ? "pull_request" : "done",
    });
  }
}

/** The blocks a new workflow can include. */
export type WorkflowBlockName = "plan" | "review" | "ai_review" | "pull_request";

/** Arguments of one of Stithy's agent tools. */
export type ToolArgs = JsonObject;

/** What an agent tool answered. */
export interface ToolResult {
  text: string;
  is_error: boolean;
}

export async function toolResult(res: APIResponse): Promise<ToolResult> {
  const out = fields(await res.json());

  return { text: text(out?.text) ?? "", is_error: out?.is_error === true };
}

export { serverPort } from "./net";

/** An init script: no WebGL, so xterm.js draws with its DOM renderer (what headless browsers show). */
export function noWebgl() {
  const getContext = HTMLCanvasElement.prototype.getContext;
  // SAFETY: the same signature as getContext; it passes everything on but WebGL.
  HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, type: string, options?: CanvasRenderingContext2DSettings) {
    if (type.startsWith("webgl")) return null;

    // SAFETY: the original getContext, called with what this one got.
    return (getContext as (type: string, options?: CanvasRenderingContext2DSettings) => RenderingContext | null).call(this, type, options);
  } as typeof getContext;
}

export interface TestProject {
  id: string;
  name: string;
  path: string;
}

let repoCount = 0;

export const test = base.extend<{
  api: Api;
  /** A fresh git repository, added as a project. */
  project: TestProject;
  /** Fails the test on uncaught errors in the page. */
  pageErrors: void;
  /** Saves a screenshot named after the viewport into e2e-results/screenshots. */
  shot: (name: string, page?: Page) => Promise<void>;
}>({
  // Playwright reads which fixtures a fixture needs from its first parameter's pattern: none here.
  // oxlint-disable-next-line no-empty-pattern
  baseURL: async ({}, use) => use(e2eEnv("URL")),
  // oxlint-disable-next-line no-empty-pattern
  storageState: async ({}, use) => use(e2eEnv("STORAGE")),

  api: async ({ page }, use) => use(new Api(page.request)),

  project: async ({ api }, use, info) => {
    const name = `${info.project.name}-${process.pid}-${++repoCount}`;
    const path = makeRepo(e2eEnv("PROJECTS"), name);
    const project = await api.call<TestProject>("POST", "/projects", { path });
    await use(project);
  },

  pageErrors: [
    async ({ page }, use) => {
      const errors: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      await use();
      expect(errors, "uncaught errors in the page").toEqual([]);
    },
    { auto: true },
  ],

  shot: async ({ page }, use, info) => {
    mkdirSync(screenshotDir, { recursive: true });
    await use(async (name, target = page) => {
      const body = await target.screenshot({ path: join(screenshotDir, `${name}-${info.project.name}.png`) });
      await info.attach(name, { body, contentType: "image/png" });
    });
  },
});

export { expect };

/** True on the phone project (layouts differ below 640px). */
export const isPhone = (page: Page) => (page.viewportSize()?.width ?? 1000) < 640;

/** Presses a workflow editor tool ("Add block", "Save to library"): on a phone Save to library is in "…". */
export async function workflowTool(page: Page, name: "Add block" | "Save to library") {
  if (isPhone(page) && name === "Save to library") {
    await page.getByRole("button", { name: "More options" }).click();
    await page.getByRole("dialog", { name: "More options" }).getByRole("button", { name, exact: true }).click();
  } else await page.getByRole("button", { name, exact: true }).click();
}

/** Picks an option of one of the app's dropdowns (a combobox with a listbox). */
/**
 * Opens a state's settings on the workflow canvas, and returns them. A click
 * dispatched: on a phone the lane may be out of sight.
 */
export async function openLane(page: Page, name: string): Promise<Locator> {
  const title = new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`);
  await page.getByTitle("State settings").filter({ has: page.locator("span.truncate", { hasText: title }) }).dispatchEvent("click");
  const settings = page.getByRole("complementary", { name: "Settings" });
  await expect(settings.getByRole("heading", { name: `State “${name}”` })).toBeVisible();

  return settings;
}

/** The board's Whose turn, in its plugin's frame. */
export function turnView(page: Page): FrameLocator {
  return page.frameLocator('iframe[title="Whose turn, a view of Whose turn"]');
}

/** The board's Table, in its plugin's frame. */
export function tableView(page: Page): FrameLocator {
  return page.frameLocator('iframe[title="Table, a view of Table"]');
}

/** An installed plugin's card in the marketplace's Installed. */
export function installedCard(page: Page, name: string): Locator {
  return page.getByRole("list", { name: "Installed" }).getByRole("listitem").filter({ has: page.getByRole("link", { name, exact: true }) });
}

export async function choose(field: Locator, option: string | RegExp) {
  await field.click();
  // In the field's own document: a plugin's frame has its own.
  await field.locator("xpath=ancestor::body").getByRole("listbox").getByRole("option", { name: option, exact: true }).click();
}

/** A 64×40 PNG. */
export const PNG = Buffer.from(
  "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",
  "base64",
);

/** Picks files with the plus button (on phones from its menu: Camera, Photos or File). */
export async function attach(page: Page, files: { name: string; mimeType: string; buffer: Buffer }[], menu: string) {
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: "Attach files" }).click();

  if (isPhone(page)) await page.getByRole("menuitem", { name: menu }).click();
  await (await chooser).setFiles(files);
}
