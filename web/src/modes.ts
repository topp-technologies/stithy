import { CircleDot, ClipboardCheck, ClipboardList, Code, Hammer, Hand, ShieldOff, ShieldQuestionMark, Zap, type LucideIcon } from "lucide-react";

import type { HarnessId, ModeSpec } from "./gen";
import { harnessCatalog, harnessDescriptor } from "./harnessCatalog";

export interface ModeInfo extends ModeSpec, ModeLook {}

interface ModeLook {
  icon: LucideIcon;
  color: string;
}

/** How a mode looks, by its id; others get a plain dot. */
const looks = new Map<string, ModeLook>(Object.entries({
  manual: { icon: Hand, color: "text-fg-2" },
  "always-ask": { icon: ShieldQuestionMark, color: "text-fg-2" },
  acceptEdits: { icon: Code, color: "text-[#c49bff]" },
  write: { icon: Code, color: "text-[#c49bff]" },
  plan: { icon: ClipboardList, color: "text-[#5fd4d4]" },
  "omp-plan": { icon: ClipboardCheck, color: "text-[#5fd4d4]" },
  auto: { icon: Zap, color: "text-accent" },
  yolo: { icon: Zap, color: "text-accent" },
  default: { icon: Hammer, color: "text-accent" },
  bypassPermissions: { icon: ShieldOff, color: "text-danger" },
}));

const withLook = (m: ModeSpec): ModeInfo => ({ ...m, ...(looks.get(m.id) ?? { icon: CircleDot, color: "text-fg-2" }) });

/** The modes an agent of `harness` can start in, in the harness's order; a chat's are Stithy's four. */
export function startModes(harness: HarnessId, chat = false): ModeInfo[] {
  const d = harnessDescriptor(harness);
  const modes = chat && d?.chat_modes.length ? d.chat_modes : d?.modes;

  return (modes ?? []).map(withLook);
}

/** The modes a running session of `harness` can switch between (Claude Code: in Shift+Tab order). */
export function switchModes(harness: HarnessId, chat = false): ModeInfo[] {
  return startModes(harness, chat).filter((m) => m.switchable);
}

/** The modes worth choosing beside "the harness's default": not the one it is in anyway (pi's Default). */
export function chosenModes(harness: HarnessId, chat = false): ModeInfo[] {
  return startModes(harness, chat).filter((m) => !m.default);
}

/** Whether a new session of `harness` is a chat: always for an ACP harness, by default where it can be one. */
export function startsAsChat(harness: HarnessId, terminal: boolean): boolean {
  const d = harnessDescriptor(harness);

  return d?.transport === "acp" || (!!d?.chat && !terminal);
}

/** The modes a workflow can switch an agent to: Claude Code's, which other harnesses map to their own. */
export function workflowModes(): ModeInfo[] {
  return switchModes("claude");
}

/** A mode's name, whichever harness has it. */
export function modeLabel(mode: string | null | undefined): string | null {
  if (!mode) return null;

  return harnessCatalog().flatMap((h) => [...h.modes, ...h.chat_modes]).find((m) => m.id === mode)?.label ?? mode;
}
