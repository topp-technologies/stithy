import { spawn, spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  createWriteStream,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { request } from "@playwright/test";

import { ADMIN, TEAMMATE } from "./env";
import { startFakeModel } from "./fake-model";
import { makeRepo } from "./repos";
import { fields, list } from "../src/parse";
import { serverPort } from "./net";
import { startRunner } from "./runner";

const here = dirname(fileURLToPath(import.meta.url));

function freePort(): Promise<number> {
  return new Promise((done, fail) => {
    const server = createServer();
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const port = serverPort(server);
      server.close(() => done(port));
    });
  });
}

async function waitForHealth(url: string, daemon: ReturnType<typeof spawn>, log: string) {
  // A fresh daemon compiles every plugin it comes with first: on a small CI runner that takes
  // longer than here.
  const tries = process.env.CI ? 600 : 100;

  for (let i = 0; i < tries; i++) {
    if (daemon.exitCode !== null) break;

    try {
      if ((await fetch(`${url}/api/health`)).ok) return;
    } catch {
      // Not listening yet.
    }

    await new Promise((r) => setTimeout(r, 200));
  }

  // Its end too: on CI the log goes with the runner.
  const tail = existsSync(log) ? readFileSync(log, "utf8").split("\n").slice(-30).join("\n") : "";

  throw new Error(`stithyd did not start${daemon.exitCode === null ? " in time" : ` (exit ${daemon.exitCode})`}, see ${log}:\n${tail}`);
}

/**
 * pi as it comes. A `pi` on PATH may be a wrapper that runs the real one with
 * the user's extensions (`exec … /nix/store/…/bin/pi --extension …`, as Nix
 * packages do), which tests shouldn't depend on: then a folder with the real
 * one, to put first on PATH.
 */
function plainPi(root: string): string | null {
  const found = spawnSync("sh", ["-c", "command -v pi"], { encoding: "utf8" }).stdout.trim();

  if (!found) return null;
  let script: string;

  try {
    script = readFileSync(found, "utf8");
  } catch {
    return null;
  }

  if (!script.startsWith("#!") || !script.includes("--extension")) return null;
  const inner = /^\s*exec\s+(?:-a\s+\S+\s+)?"?(\/\S+\/bin\/pi)"?\s/m.exec(script)?.[1];

  if (!inner || !existsSync(inner)) return null;
  const dir = join(root, "plain-pi");
  mkdirSync(dir);
  symlinkSync(inner, join(dir, "pi"));

  return dir;
}

/**
 * Starts a fresh stithyd for the run: its own data dir, project root, port and
 * tmux socket, an admin user, and the fake harness first on its PATH.
 * Returns the teardown.
 */
/**
 * Runs cut off before their teardown (a killed run) leave their tmux servers,
 * with every agent in them, and their folder. Those older than half a day go:
 * a run still going is never that old.
 */
function sweepAbandonedRuns() {
  const old = Date.now() - 12 * 3600_000;

  for (const name of readdirSync(tmpdir()).filter((n) => n.startsWith("stithy-e2e-"))) {
    const dir = join(tmpdir(), name);

    try {
      if (statSync(dir).mtimeMs > old) continue;

      for (const sub of readdirSync(dir).filter((d) => d.startsWith("tmux-"))) {
        for (const socket of readdirSync(join(dir, sub))) spawnSync("tmux", ["-S", join(dir, sub, socket), "kill-server"], { stdio: "ignore" });
      }

      rmSync(dir, { recursive: true, force: true });
    } catch {
      // Someone else's, or gone already.
    }
  }
}

/** The catalog the daemon installs its plugins from (target/catalog, found beside target/debug), from the built web UI's views. */
function buildCatalog() {
  if (process.env.STITHY_CATALOGS) return;
  const repo = resolve(here, "../..");
  const run = spawnSync("cargo", ["run", "-q", "-p", "stithy-catalog-tool", "--", "--fresh"], { cwd: repo, encoding: "utf8" });

  if (run.status !== 0) throw new Error(`building the catalog failed:\n${run.stderr}`);
}

export default async function globalSetup() {
  // With playwright.real.config.ts: real Claude Code and pi, which spend tokens.
  const real = process.env.STITHY_E2E_REAL === "1";
  const stithyd = resolve(process.env.STITHYD ?? join(here, "../../target/debug/stithyd"));
  sweepAbandonedRuns();
  buildCatalog();
  const root = mkdtempSync(join(tmpdir(), "stithy-e2e-"));
  const projects = join(root, "projects");
  mkdirSync(projects);
  makeRepo(projects, "sample");

  // A checkout without the executable bit would fall through to a real `claude`.
  const fakeHarness = join(here, "fake-harness");
  chmodSync(join(fakeHarness, "claude"), 0o755);

  const port = await freePort();
  const url = `http://127.0.0.1:${port}`;
  const socket = `stithy-e2e-${port}`;
  const pi = plainPi(root);
  const path = [real ? null : fakeHarness, pi, process.env.PATH ?? ""].filter((p) => p !== null).join(":");

  const env: NodeJS.ProcessEnv = {
    ...process.env,
    STITHY_DATA_DIR: join(root, "data"),
    STITHY_LISTEN: `127.0.0.1:${port}`,
    // tmux leaves its socket file behind; keep it in the run's folder.
    TMUX_TMPDIR: root,
    STITHY_ALLOWED_PROJECT_ROOTS: JSON.stringify([projects]),
    // The tutorial's demo agent, without its pauses for people to follow along.
    STITHY_DEMO_DELAY_MS: "50",
    // Time triggers looked at every 2 s, so a minute's wait fires soon after.
    STITHY_TIMER_SECS: "2",
    PATH: path,
    // What sandboxed agents keep between sessions (pi's compile caches).
    XDG_CACHE_HOME: join(root, "xdg-cache"),
    // The plugins' compiled WebAssembly, shared by every daemon of the run (the tests' own inherit it):
    // each would otherwise compile all the plugins it comes with again, which takes longer than a
    // test waits for it to start on a small CI runner.
    STITHY_PLUGIN_CACHE: join(root, "wasmtime-cache"),
    RUST_LOG: "stithyd=info",
    // Short, so a test can see a quiet agent marked; long enough not to touch
    // others. Real agents keep the default.
  };

  if (!real) env.STITHY_QUIET_AFTER_SECS = "20";

  // Its own (empty) config file: never the machine's /etc/stithy/config.toml,
  // whose public_url would refuse the browser's requests from this origin.
  const config = join(root, "config.toml");
  writeFileSync(config, "");
  env.STITHY_CONFIG = config;

  // Notification emails go to a sendmail stand-in that keeps each in the run's folder.
  const mail = join(root, "mail");
  mkdirSync(mail);
  const sendmail = join(root, "sendmail");
  writeFileSync(sendmail, `#!/bin/sh\ncat > "${mail}/$(date +%s%N).eml"\n`);
  chmodSync(sendmail, 0o755);
  env.STITHY_EMAIL__FROM = "Stithy <stithy@example.com>";
  env.STITHY_EMAIL__TRANSPORT = "sendmail";
  env.STITHY_EMAIL__SENDMAIL_COMMAND = sendmail;
  env.STITHY_E2E_MAIL = mail;
  // Files sent along with prompts land here, not in the user's own data dir.
  env.XDG_DATA_HOME = join(root, "xdg-data");
  // Claude Code (the fake one, or the real one) keeps its config, transcripts
  // and login state in the run's own dir, never in the user's ~/.claude.
  env.CLAUDE_CONFIG_DIR = join(root, "claude");
  mkdirSync(env.CLAUDE_CONFIG_DIR);

  if (real) {
    // Skip the first-run screens. Trust goes by repository, not by a parent
    // folder, so tests trust each project they make (see real/kanban.spec.ts).
    writeFileSync(join(env.CLAUDE_CONFIG_DIR, ".claude.json"), JSON.stringify({ hasCompletedOnboarding: true }));
  } else {
    writeFileSync(join(env.CLAUDE_CONFIG_DIR, "fake-transcripts"), "");

    // The fake suite never gets credentials for real models.
    for (const key of ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "OPENROUTER_API_KEY"]) delete env[key];
  }

  // pi too gets an agent dir of the run's own. Without real models it talks
  // to a fake one.
  const model = real ? null : await startFakeModel();
  env.PI_CODING_AGENT_DIR = join(root, "pi");
  env.PI_OFFLINE = "1";
  mkdirSync(env.PI_CODING_AGENT_DIR);

  if (model) {
    writeFileSync(
      join(env.PI_CODING_AGENT_DIR, "models.json"),
      JSON.stringify({
        providers: {
          fake: {
            baseUrl: model.url,
            api: "openai-completions",
            apiKey: "fake",
            models: [
              { id: "fake-model", contextWindow: 100000 },
              // Priced, for budgets: $1.22 a call (1,200 tokens in, 20 out).
              { id: "fake-priced", contextWindow: 100000, cost: { input: 1000, output: 1000, cacheRead: 0, cacheWrite: 0 } },
            ],
          },
        },
      }),
    );
  }

  writeFileSync(
    join(env.PI_CODING_AGENT_DIR, "settings.json"),
    JSON.stringify({
      defaultProvider: model ? "fake" : undefined,
      defaultModel: model ? "fake-model" : undefined,
      quietStartup: true,
      lastChangelogVersion: "99.0.0",
    }),
  );

  // Oh My Pi too: an agent dir of the run's own with the fake model, past its
  // first-run setup. With real models it uses the user's own (logged-in) one.
  if (model) {
    env.STITHY_OMP_AGENT_DIR = join(root, "omp");
    mkdirSync(env.STITHY_OMP_AGENT_DIR);
    writeFileSync(
      join(env.STITHY_OMP_AGENT_DIR, "models.yml"),
      `providers:\n  fake:\n    baseUrl: ${model.url}\n    api: openai-completions\n    apiKey: fake\n    models:\n      - id: fake-model\n        contextWindow: 100000\n`,
    );
    writeFileSync(
      join(env.STITHY_OMP_AGENT_DIR, "config.yml"),
      "setupVersion: 2\nmodelRoles:\n  default: fake/fake-model\n",
    );
    const omp = spawnSync("omp", ["--version"], { encoding: "utf8" });
    const version = /([0-9]+\.[0-9]+\.[0-9]+)/.exec(omp.stdout ?? "")?.[1];

    if (version) writeFileSync(join(env.STITHY_OMP_AGENT_DIR, "last-changelog-version"), version);
  }

  delete env.TMUX;
  delete env.DATABASE_URL;
  mkdirSync(join(root, "data"));

  const added = spawnSync(stithyd, ["user", "add", ADMIN.username, "--admin"], {
    env,
    input: `${ADMIN.password}\n`,
    encoding: "utf8",
  });

  if (added.status !== 0) throw new Error(`stithyd user add failed: ${added.error ?? added.stderr}`);

  // A team's tests: a second person signs in here (playwright.team.config.ts).
  if (process.env.STITHY_E2E_TEAM) {
    const teammate = spawnSync(stithyd, ["user", "add", TEAMMATE.username], { env, input: `${TEAMMATE.password}\n`, encoding: "utf8" });

    if (teammate.status !== 0) throw new Error(`stithyd user add failed: ${teammate.error ?? teammate.stderr}`);
  }

  const log = join(root, "stithyd.log");
  const out = createWriteStream(log);
  const daemon = spawn(stithyd, ["serve", "--dev"], { env, cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  daemon.stdout.pipe(out);
  daemon.stderr.pipe(out);
  await waitForHealth(url, daemon, log);

  // Tests start logged in; the login test clears this.
  const storage = join(root, "admin.json");
  const api = await request.newContext({ baseURL: url });
  const login = await api.post("/api/auth/login", { data: ADMIN });

  if (!login.ok()) throw new Error(`login failed: ${login.status()} ${await login.text()}`);
  await api.storageState({ path: storage });

  // Agents run only on runners: the admin's, and in a team's tests the teammate's.
  const runners = [await startRunner({ stithyd, env, url, username: ADMIN.username, dir: join(root, "runner"), socket, api })];

  if (process.env.STITHY_E2E_TEAM) {
    runners.push(
      await startRunner({
        stithyd,
        env,
        url,
        username: TEAMMATE.username,
        dir: join(root, "teammate-runner"),
        socket: `${socket}-teammate`,
        api,
      }),
    );
  }

  const harnesses = list(await (await api.get("/api/harnesses")).json()) ?? [];
  const claude = harnesses.map(fields).find((h) => h?.harness === "claude");

  if (real ? claude?.path === join(fakeHarness, "claude") : claude?.path !== join(fakeHarness, "claude")) {
    throw new Error(`stithyd would run ${claude?.path}, ${real ? "not the real Claude Code" : "not the fake harness"}`);
  }

  await api.dispose();

  // Tests that need a daemon of their own (one owner each) start it like this one.
  const envFile = join(root, "daemon-env.json");
  writeFileSync(envFile, JSON.stringify({ stithyd, env }));

  // Workers inherit these.
  process.env.STITHY_E2E_DAEMON = envFile;
  process.env.STITHY_E2E_URL = url;
  process.env.STITHY_E2E_MAIL = mail;
  process.env.STITHY_E2E_STORAGE = storage;
  process.env.STITHY_E2E_PROJECTS = projects;

  // The folder with the plain pi, when `pi` is the user's wrapper (one test runs the wrapper).
  if (pi) process.env.STITHY_E2E_PLAIN_PI = pi;
  process.env.STITHY_E2E_TMUX_SOCKET = socket;
  process.env.STITHY_E2E_CLAUDE_CONFIG = env.CLAUDE_CONFIG_DIR;
  // The daemon's direnv keeps what is allowed here.
  process.env.STITHY_E2E_XDG_DATA = env.XDG_DATA_HOME;

  return async () => {
    await model?.close();
    runners.forEach((r) => r.stop());
    daemon.kill("SIGTERM");
    await new Promise<void>((done) => {
      if (daemon.exitCode !== null) return done();
      const timer = setTimeout(() => (daemon.kill("SIGKILL"), done()), 5000);
      daemon.once("exit", () => (clearTimeout(timer), done()));
    });
    spawnSync("tmux", ["-L", socket, "kill-server"], { env, stdio: "ignore" });

    // Own daemons' tmux servers that a killed worker left: their sockets are in
    // this run's folder, which goes next, and with it the way to reach them.
    for (const dir of readdirSync(root).filter((d) => d.startsWith("tmux-"))) {
      for (const name of readdirSync(join(root, dir)).filter((n) => n.startsWith("stithy-own-"))) {
        spawnSync("tmux", ["-S", join(root, dir, name), "kill-server"], { env, stdio: "ignore" });
      }
    }

    // The daemon's log outlives the run's folder: a test that failed on something
    // the daemon only logged (a sync's error, say) can be read up afterwards.
    const results = join(dirname(fileURLToPath(import.meta.url)), "..", "e2e-results");

    mkdirSync(results, { recursive: true });

    if (existsSync(log)) copyFileSync(log, join(results, "stithyd.log"));

    if (process.env.STITHY_E2E_KEEP) console.log(`kept ${root}`);
    else rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });

    // Real omp keeps its sessions in the user's own agent dir, named after the
    // run's projects (`-tmp-stithy-e2e-<id>-…`); they go with the run.
    if (real) {
      const sessions = join(homedir(), ".omp/agent/sessions");
      const prefix = `-tmp-${basename(root)}-`;

      for (const name of existsSync(sessions) ? readdirSync(sessions) : []) {
        if (name.startsWith(prefix)) rmSync(join(sessions, name), { recursive: true, force: true });
      }
    }
  };
}
