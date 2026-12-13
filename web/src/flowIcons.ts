import { Bot, CalendarClock, CircleAlert, CircleArrowRight, CircleCheck, CircleCheckBig, CircleHelp, CircleSlash, FileText, Gauge, GitBranch, GitCommitHorizontal, GitCompareArrows, GitPullRequest, GitPullRequestCreate, Hand, Hourglass, ListChecks, LogIn, MessageCircleQuestion, MessageSquareText, MessagesSquare, MousePointerClick, OctagonX, Power, Puzzle, Repeat, Send, Signpost, Sparkles, Split, SquarePlus, SquareTerminal, Tag, Upload, Users, Waypoints, Webhook, Workflow, Shield, ShieldCheck, type LucideIcon } from "lucide-react";

import type { StepType } from "./api";
import { kindInfo } from "./flowKinds";

/** Each kind of node's icon, in both editors. */
const kindIcons: Record<StepType, LucideIcon> = {
  button: MousePointerClick,
  entered: LogIn,
  agent_finished: CircleCheck,
  agent_failed: CircleAlert,
  agent_waiting: MessageCircleQuestion,
  session_exited: Power,
  spawned_done: Users,
  ensure_worktree: GitBranch,
  start_session: Bot,
  send_prompt: Send,
  set_mode: Gauge,
  capture_document: FileText,
  stop_sessions: OctagonX,
  record_round: Repeat,
  issue_closed: CircleSlash,
  issue_commented: MessageSquareText,
  run_command: SquareTerminal,
  if: Split,
  decide: Signpost,
  decide_by_script: Waypoints,
  pull_request: GitPullRequest,
  branch: GitCompareArrows,
  waited: Hourglass,
  commit: GitCommitHorizontal,
  push: Upload,
  open_pull_request: GitPullRequestCreate,
  post_replies: MessagesSquare,
  set_ticket_status: Tag,
  set_stage: ListChecks,
  move_to: CircleArrowRight,
  schedule: CalendarClock,
  issue: MessageSquareText,
  webhook: Webhook,
  manual: Hand,
  checks: CircleCheckBig,
  checks_passed: ShieldCheck,
  require: Shield,
  finished: Workflow,
  tag: Tag,
  create_task: SquarePlus,
  ask_assistant: Sparkles,
  branch_pushed: GitCommitHorizontal,
};

/** A kind's icon: a plugin's step a puzzle piece, its gate a shield; one this page doesn't know a question mark. */
export function kindIcon(kind: string): LucideIcon {
  if (isStepType(kind)) return kindIcons[kind];

  if (kind.includes("/")) return kindInfo(kind)?.group === "gate" ? ShieldCheck : Puzzle;

  return CircleHelp;
}

/** One of Stithy's own kinds (a plugin's is `<plugin>/<kind>`, see plugins.ts). */
export const isStepType = (kind: string): kind is StepType => Object.hasOwn(kindIcons, kind);
