import type { HarnessDescriptor, HarnessId } from "./gen";

/**
 * The server's harnesses (`GET /harness-catalog`), kept here by
 * `harnessCatalogQuery`, which the app loads before it shows a page, and
 * loads again when an admin adds, removes or turns off a harness plugin.
 */
let catalog = new Map<HarnessId, HarnessDescriptor>();

export function setHarnessCatalog(list: HarnessDescriptor[]) {
  catalog = new Map(list.map((h) => [h.id, h]));
}

/** What the server knows about a harness, if it has it. */
export function harnessDescriptor(h: HarnessId): HarnessDescriptor | undefined {
  return catalog.get(h);
}

/** Every harness the server has, in its order. */
export function harnessCatalog(): HarnessDescriptor[] {
  return [...catalog.values()];
}

/** The harness agents run in when nothing names one: the server's first that isn't only for the tutorial. */
export function preferredHarness(): HarnessId {
  return harnessCatalog().find((h) => !h.tutorial_only)?.id ?? harnessCatalog()[0]?.id ?? "default";
}

/** A harness from a form field (a select of harnesses), else the preferred one. */
export function harnessOf(value: string): HarnessId {
  return catalog.has(value) ? value : preferredHarness();
}

/** "Claude Code". */
export function harnessName(h: HarnessId): string {
  return catalog.get(h)?.name ?? h;
}

/** "Claude", where space is short. */
export function shortHarnessName(h: HarnessId): string {
  return catalog.get(h)?.short_name ?? h;
}
