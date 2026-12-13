import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import type { Browser, BrowserContext, Locator, Page } from "@playwright/test";

import { Api, noWebgl } from "../e2e/fixtures";
import { startDaemon, type OwnDaemon } from "../e2e/own-daemon";

// What the scenes share: a browser like a visitor's (signed in to the test
// daemon), a pointer that is seen in recordings, and where the files go.

/** Where the website takes its media from. */
export const OUT = join(dirname(fileURLToPath(import.meta.url)), "../../site/public/media");

export const DESKTOP = { width: 1440, height: 900 };

/** The desktop stills: smaller than the recording, so the app's text stays readable when the site shows them beside text. */
export const STILL = { width: 1180, height: 740 };

/** A phone a little shorter than most, so the pictures aren't mostly empty below. */
export const PHONE = { width: 390, height: 700 };

// One daemon for all scenes (they run one after another in one worker), with
// an owner called "demo": the example project is named after its owner.
let daemon: OwnDaemon | null = null;

export interface Stage {
  context: BrowserContext;
  page: Page;
  api: Api;
  /** The daemon's data folder: what the API can't set (a task's age) is written to its database. */
  dataDir: string;
  /** Where a recording starts (what comes before is cut: the first page loading) and, called again, where it ends. */
  mark: () => void;
  /** The frame the website shows before the recording plays, as `<name>.jpg`: now (else its first frame). */
  poster: () => void;
  /** Closes the browser; a recording is then saved as `<name>.mp4` and `<name>.webm`, with `<name>.jpg` as its poster. */
  close: () => Promise<void>;
}

/** A pointer drawn in the page, which a recording otherwise doesn't show. */
function pointer() {
  addEventListener("DOMContentLoaded", () => {
    const dot = document.createElement("div");

    dot.setAttribute("aria-hidden", "true");
    dot.style.cssText =
      "position:fixed;left:0;top:0;width:22px;height:22px;margin:-11px 0 0 -11px;border-radius:50%;" +
      "background:rgba(255,122,47,.35);border:2px solid #ff7a2f;z-index:2147483647;pointer-events:none;" +
      "transition:transform .12s,background .12s;transform:translate(-100px,-100px)";
    document.body.append(dot);
    let at = "translate(-100px,-100px)";

    addEventListener("mousemove", (e) => {
      at = `translate(${e.clientX}px,${e.clientY}px)`;
      dot.style.transform = at;
    }, true);
    addEventListener("mousedown", () => {
      dot.style.transform = `${at} scale(.7)`;
      dot.style.background = "rgba(255,122,47,.7)";
    }, true);
    addEventListener("mouseup", () => {
      dot.style.transform = at;
      dot.style.background = "rgba(255,122,47,.35)";
    }, true);
  });
}

export async function stage(
  browser: Browser,
  { viewport = DESKTOP, record, phone = false }: { viewport?: { width: number; height: number }; record?: string; phone?: boolean } = {},
): Promise<Stage> {
  daemon ??= await startDaemon(undefined, { username: "demo", password: "demo-password-1" });
  // Outside site/public: the preview of the site watches that folder.
  const videoDir = mkdtempSync(join(tmpdir(), "stithy-media-"));

  const context = await browser.newContext({
    baseURL: daemon.url,
    viewport,
    // Sharp stills; a recording keeps the page's own size.
    deviceScaleFactor: record ? 1 : 2,
    isMobile: phone,
    hasTouch: phone,
    colorScheme: "dark",
    recordVideo: record ? { dir: videoDir, size: viewport } : undefined,
  });

  await context.addInitScript(noWebgl);
  await context.request.post("/api/auth/login", { data: daemon.owner });

  if (record) await context.addInitScript(pointer);
  const page = await context.newPage();
  // The recording starts with the page.
  const t0 = Date.now();
  const marks: number[] = [];
  let posterAt: number | undefined;

  mkdirSync(OUT, { recursive: true });

  return {
    context,
    page,
    api: new Api(page.request),
    dataDir: daemon.dataDir,
    mark: () => {
      marks.push((Date.now() - t0) / 1000);
    },
    poster: () => {
      posterAt = (Date.now() - t0) / 1000;
    },
    close: async () => {
      const video = page.video();
      await context.close();

      if (!record || !video) return;
      // Made beside the raw recording and copied over the old files when done: files appearing, moving
      // and vanishing in site/public made a running preview of the site lose the video (404) until restarted.
      encode(await video.path(), record, videoDir, marks[0] ?? 0, marks[1], posterAt);
      rmSync(videoDir, { recursive: true, force: true });
    },
  };
}

export function ffmpeg(...args: string[]) {
  const run = spawnSync("ffmpeg", ["-y", "-loglevel", "error", ...args], { encoding: "utf8" });

  if (run.status !== 0) throw new Error(`ffmpeg ${args.join(" ")}: ${run.stderr}`);
}

/** Playwright's recording as the website plays it, `from` seconds to `to`: MP4 (H.264, which every browser plays) and a poster. */
function encode(raw: string, name: string, work: string, from: number, to?: number, poster = from) {
  const out = (ext: string) => join(work, `${name}.${ext}`);
  const cut = ["-ss", from.toFixed(2), ...(to === undefined ? [] : ["-to", to.toFixed(2)]), "-i", raw];

  ffmpeg(...cut, "-c:v", "libx264", "-preset", "medium", "-crf", "24", "-pix_fmt", "yuv420p", "-movflags", "+faststart", "-an", out("mp4"));
  ffmpeg("-ss", poster.toFixed(2), "-i", raw, "-frames:v", "1", "-q:v", "3", out("jpg"));

  for (const ext of ["mp4", "jpg"]) copyFileSync(out(ext), join(OUT, `${name}.${ext}`));
}

/** Moves the pointer to the middle of `target` the way a hand would, then waits a moment. */
export async function point(page: Page, target: Locator, pause = 350) {
  await target.scrollIntoViewIfNeeded();
  const box = await target.boundingBox();

  if (!box) throw new Error(`nothing to point at: ${target.toString()}`);
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 25 });
  await page.waitForTimeout(pause);
}

/** Points at `target`, then clicks it. */
export async function press(page: Page, target: Locator) {
  await point(page, target);
  await target.click();
}

/** A still of the page (or of `target`) as `<name>.webp`: lossless, at twice the size for sharp screens, a third of a PNG's bytes. */
export async function still(page: Page, name: string, target?: Locator | Crop) {
  // The symbol fonts the terminal falls back to load only once a glyph needs them.
  await page.evaluate(() => Promise.all([document.fonts.load('16px "Noto Sans Symbols 2"', "●❯"), document.fonts.load('16px "Noto Sans Symbols"', "⎿")]).then(() => document.fonts.ready));
  await page.waitForTimeout(600);
  const work = mkdtempSync(join(tmpdir(), "stithy-still-"));
  const path = join(work, `${name}.png`);

  if (target && "screenshot" in target) await target.screenshot({ path, animations: "disabled" });
  else await page.screenshot({ path, animations: "disabled", clip: target ? { x: 0, y: 0, ...target } : undefined });
  ffmpeg("-i", path, "-c:v", "libwebp", "-lossless", "1", "-compression_level", "6", join(work, `${name}.webp`));
  copyFileSync(join(work, `${name}.webp`), join(OUT, `${name}.webp`));

  // The picture a link shows when shared: JPEG at 1200 pixels wide, which every site reads.
  // For links shared elsewhere: the top of the board, at the 1200 × 630 previews expect.
  if (name === "board") ffmpeg("-i", path, "-vf", "scale=1200:-2,crop=1200:630:0:0", "-q:v", "3", join(OUT, "og.jpg"));

  rmSync(work, { recursive: true, force: true });
}

/** The part of the page to keep, in CSS pixels: from its top left corner, or from `x`, `y`. */
export interface Crop {
  x?: number;
  y?: number;
  width: number;
  height: number;
}

/** Lets a viewer read what is on the screen. */
export const beat = (page: Page, ms = 1200) => page.waitForTimeout(ms);
