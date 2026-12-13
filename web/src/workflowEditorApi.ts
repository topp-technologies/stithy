import type { BlockIssue, Workflow } from "./api";

/** What the workflow editor lets the library's parts do with the draft. */
export interface WorkflowEditorApi {
  projectId: string;
  draft: Workflow;
  /** The draft differs from the saved workflow. */
  dirty: boolean;
  /** A change to the draft, e.g. a block added. */
  setDraft: (wf: Workflow) => void;
  /** A new draft altogether (selection and marks cleared), e.g. a template. */
  replace: (wf: Workflow) => void;
  /** Marks what to check on the canvas, as an added block does; `base` is the draft they're about. */
  /** `action`: what happened to it, for the wording ("adding" by default, "updating" for a new version). */
  showIssues: (label: string, issues: BlockIssue[], base: Workflow, action?: "adding" | "updating") => void;
}
