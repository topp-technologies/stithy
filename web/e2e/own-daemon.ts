import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { request, type Browser, type Page } from "@playwright/test";

import { Api, expect, isPhone } from "./fixtures";
import { serverPort } from "./net";
import { startRunner, type Runner } from "./runner";

// A daemon of a test's own: Community has one user, its owner, so a test
// that needs a fresh user (the tutorial keeps its progress per user) gets a
// fresh daemon instead, set up like the shared one.

const OWNER = { username: "owner", password: "owner-password-1" };

// What's still running: stopped when the worker ends, also after a failed or
// timed-out test that never got to its `close`.
const running = new Set<() => void>();

process.once("exit", () => running.forEach((stop) => stop()));

function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => {
      const port = serverPort(server);
      server.close(() => (port ? resolve(port) : reject(new Error("no port"))));
    });
  });
}

/** A daemon started by `startDaemon`. */
export interface OwnDaemon {
  url: string;
  owner: { username: string; password: string };
  /** Its data folder (`stithy.db` is in it). */
  dataDir: string;
  /** Stops it at once and removes its folder. */
  stop: () => void;
  /** Stops it gently, then removes its folder. */
  close: () => Promise<void>;
  /** Stops it and starts it again on the same data and port: its runner and agents keep running. */
  restart: () => Promise<void>;
}

/**
 * A fresh daemon, set up like the shared one, with `owner` as its one user and their runner
 * (none with `withRunner` false); `overrides` change its environment.
 */
export async function startDaemon(
  overrides: (base: NodeJS.ProcessEnv) => NodeJS.ProcessEnv = () => ({}),
  owner = OWNER,
  withRunner = true,
): Promise<OwnDaemon> {
  const shared = process.env.STITHY_E2E_DAEMON;

  if (!shared) throw new Error("STITHY_E2E_DAEMON is not set; run the tests through playwright.config.ts");
  // SAFETY: global-setup wrote this file with these fields, for the tests' own daemons.
  const { stithyd, env: base } = JSON.parse(readFileSync(shared, "utf8")) as { stithyd: string; env: NodeJS.ProcessEnv };
  const root = mkdtempSync(join(tmpdir(), "stithy-own-"));
  const port = await freePort();
  const socket = `stithy-own-${port}`;

  const env: NodeJS.ProcessEnv = {
    ...base,
    STITHY_DATA_DIR: join(root, "data"),
    STITHY_LISTEN: `127.0.0.1:${port}`,
    XDG_DATA_HOME: join(root, "xdg-data"),
    XDG_CACHE_HOME: join(root, "xdg-cache"),
  };

  Object.assign(env, overrides(base));
  const added = spawnSync(stithyd, ["user", "add", owner.username], { env, input: `${owner.password}\n`, encoding: "utf8" });

  if (added.status !== 0) throw new Error(`stithyd user add failed: ${added.stderr}`);
  // STITHY_E2E_LOGS=<folder> keeps each daemon's log, to see why a request failed.
  const logs = process.env.STITHY_E2E_LOGS;
  const dlog = logs ? openSync(join(logs, `${port}.log`), "a") : "ignore";
  const serve = () => spawn(stithyd, ["serve", "--dev"], { env, cwd: root, stdio: ["ignore", dlog, dlog] });
  let daemon = serve();
  let runner: Runner | null = null;

  // Synchronous, so it also runs on the worker's exit. Only this daemon's own tmux server.
  const stop = () => {
    if (!running.delete(stop)) return;
    daemon.kill("SIGKILL");
    runner?.stop();
    // The killed agents may still be writing, so the folder can fill up again while it is removed.
    // A leftover in the temp folder is no reason to fail a test.

    for (let attempt = 0; attempt < 5; attempt++) {
      try {
        rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });

        return;
      } catch {
        spawnSync("sleep", ["0.2"]);
      }
    }
  };

  running.add(stop);

  const url = `http://127.0.0.1:${port}`;

  const healthy = async () => {
    try {
      await expect
        // A CI runner's few cores are busy with the browsers too: give it a minute.
        .poll(async () => (await fetch(`${url}/api/health`).catch(() => null))?.ok ?? false, { timeout: process.env.CI ? 60_000 : 15_000 })
        .toBe(true);
    } catch (e) {
      stop();
      throw e;
    }
  };

  await healthy();

  // Its owner's runner, where their agents run.
  if (withRunner) {
    const asOwner = await request.newContext({ baseURL: url });

    try {
      expect((await asOwner.post("/api/auth/login", { data: owner })).ok()).toBe(true);
      runner = await startRunner({ stithyd, env, url, username: owner.username, dir: join(root, "runner"), socket, api: asOwner });
    } catch (e) {
      stop();
      throw e;
    } finally {
      await asOwner.dispose();
    }
  }

  return {
    url,
    owner,
    dataDir: env.STITHY_DATA_DIR!,
    stop,
    close: async () => {
      daemon.kill("SIGTERM");
      await new Promise((done) => setTimeout(done, 300));
      stop();
    },
    restart: async () => {
      const exited = new Promise((done) => daemon.once("exit", done));
      daemon.kill("SIGTERM");
      await exited;
      daemon = serve();
      await healthy();
    },
  };
}

/**
 * A fresh daemon with its owner signed in, in a browser like `like`'s, and their runner (none with
 * `withRunner` false); `overrides` change its environment.
 */
export async function ownDaemon(browser: Browser, like: Page, overrides: (base: NodeJS.ProcessEnv) => NodeJS.ProcessEnv = () => ({}), withRunner = true) {
  const daemon = await startDaemon(overrides, OWNER, withRunner);

  const context = await browser.newContext({
    baseURL: daemon.url,
    viewport: like.viewportSize(),
    isMobile: isPhone(like),
    hasTouch: isPhone(like),
  });

  expect((await context.request.post("/api/auth/login", { data: daemon.owner })).ok()).toBe(true);
  const page = await context.newPage();
  page.setDefaultTimeout(15_000);

  return {
    page,
    api: new Api(page.request),
    restart: daemon.restart,
    close: async () => {
      await context.close();
      await daemon.close();
    },
  };
}
