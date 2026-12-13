// SPDX-License-Identifier: MIT OR Apache-2.0 (Copyright 2026 Thomas Topp)
// Stithy's API types for plugin views, generated from the server's (web/src/gen).
// import type { Task, Board } from "./stithy-api"; after saving it as stithy-api.d.ts.


export type Access = "read_only" | "edit";


/**
 * What an admin entered in Settings → Agents. Its variables (keys and the
 * like) are set on each runner, in its `runner.toml`, never on the server.
 */
export type AcpAgent = { 
/**
 * Made from the name when it is added; its harness is `acp-<slug>`.
 */
slug: string, name: string, 
/**
 * The program, by name on the account's PATH or by its path.
 */
command: string, args: Array<string>, 
/**
 * Where it keeps its own files (`~/.gemini`, `$XDG_CONFIG_HOME/x`): it may
 * write there in the sandbox.
 */
files: Array<string>, };


/**
 * An ACP agent as an admin adds or changes it.
 */
export type AcpAgentInput = { name: string, command: string, args: Array<string>, files: Array<string>, };


export type ActiveAgent = { project_name: string, task: TaskRef | null, 
/**
 * Harness-internal sub-agents still running.
 */
subagents: Array<Subrun>, 
/**
 * Its last few steps, oldest first.
 */
recent: Array<string>, id: SessionId, project_id: ProjectId, worktree_id: WorktreeId, 
/**
 * The task the session works on, if any.
 */
task_id: TaskId | null, harness: HarnessId, 
/**
 * The model it was started with, then the one its transcript last named.
 * `None` until known (the harness's default).
 */
model: string | null, 
/**
 * The profile it was started with.
 */
profile_id: ProfileId | null, 
/**
 * The app user it runs for: who started it, or whose agent spawned it.
 */
user_id: UserId | null, 
/**
 * The runner it runs on (its id); always set for new sessions (`None`: from before Stithy ran agents only on runners).
 */
run_as: string | null, 
/**
 * The harness's own conversation id, once known.
 */
harness_session_id: string | null, parent_id: SessionId | null, relation: Relation, title: string, state: SessionState, 
/**
 * Short human-friendly number within the project (`#3`).
 */
number: number, 
/**
 * tmux session name while running.
 */
terminal: string, 
/**
 * What the agent is doing right now, e.g. "Bash: cargo test".
 */
activity: string | null, 
/**
 * Claude Code's permission mode (`manual`, `acceptEdits`, `plan`, `auto`, ...)
 * as last seen; None until known or for harnesses without modes.
 */
permission_mode: string | null, 
/**
 * While a turn runs: when the agent last showed a sign of progress (a
 * hook, a transcript write), set once it has shown none for a while. It
 * may be stuck, or running something long and quiet.
 */
quiet_since: number | null, 
/**
 * While a usage limit stops it: when Stithy sends it on (unix seconds),
 * the limit's reset or a retry.
 */
resume_at: number | null, 
/**
 * The library agent it runs as (see [`crate::library`]).
 */
agent: string | null, 
/**
 * Its part in the task's workflow, e.g. `builder` or `reviewer`.
 */
role: string | null, 
/**
 * The plugin it develops (its id), in the collection that is its
 * project (role [`crate::collection::PLUGIN_DEV_ROLE`]).
 */
plugin_id: string | null, 
/**
 * It runs in a sandbox (see [`crate::sandbox`]): only its worktree is writable.
 */
sandboxed: boolean, 
/**
 * A chat over ACP rather than a terminal.
 */
chat: boolean, 
/**
 * Why not, when it was started without one (none for sessions started
 * before Stithy had a sandbox).
 */
unsandboxed: Unsandboxed | null, 
/**
 * Who started it when not a person, as a timeline actor
 * (`<plugin>:<label>`, e.g. `automations:Nightly`); `None`:
 * [`Self::user_id`] did.
 */
started_by: string | null, 
/**
 * How its agent ended, when Stithy saw it end (see [`exit_wrapper`]).
 */
exit: SessionExit | null, 
/**
 * The tokens it used and their cost, as its transcript last showed.
 */
spent: TokenUsage | null, created_at: number, updated_at: number, };


export type AddBlock = { workflow: Workflow, block: WorkflowBlock, at: BlockPlacement, back_to?: string, };


export type AddForPeople = { 
/**
 * A plugin collection's catalog.
 */
catalog: string, id: string, };


export type AddRequest = { 
/**
 * The catalog's id.
 */
catalog: string, 
/**
 * `workflow`, `block`, or `item` (of a category a plugin adds).
 */
kind: EntryKind, id: string, version?: string, 
/**
 * Its name in the library; the catalog's when left out.
 */
name?: string, 
/**
 * Takes the place of the person's entry of that name.
 */
replace: boolean, 
/**
 * The person saw which plugins it needs and what they may do: install
 * those not installed, allowed what they ask.
 */
install_plugins: boolean, 
/**
 * An item's project, when its category goes into one.
 */
project?: string, };


/**
 * A workflow or block added to the library, and the plugins installed for it.
 */
export type Added = { 
/**
 * The library's new entry (a workflow, a block).
 */
entry?: LibraryEntry, 
/**
 * Where an item went, as its plugin says (its page).
 */
link?: string, plugins: Array<PluginInfo>, };


/**
 * What the user changed about the agents a button press starts, over the
 * workflow's "Start an agent" steps. Empty fields keep the step's value.
 */
export type AgentOverride = { harness?: HarnessId, model?: string, 
/**
 * A profile name.
 */
profile?: string, mode?: string, 
/**
 * A library agent; an empty one starts none.
 */
agent?: string, };


export type AgentSandbox = "inherit" | "off";


export type AgentSession = { id: SessionId, project_id: ProjectId, worktree_id: WorktreeId, 
/**
 * The task the session works on, if any.
 */
task_id: TaskId | null, harness: HarnessId, 
/**
 * The model it was started with, then the one its transcript last named.
 * `None` until known (the harness's default).
 */
model: string | null, 
/**
 * The profile it was started with.
 */
profile_id: ProfileId | null, 
/**
 * The app user it runs for: who started it, or whose agent spawned it.
 */
user_id: UserId | null, 
/**
 * The runner it runs on (its id); always set for new sessions (`None`: from before Stithy ran agents only on runners).
 */
run_as: string | null, 
/**
 * The harness's own conversation id, once known.
 */
harness_session_id: string | null, parent_id: SessionId | null, relation: Relation, title: string, state: SessionState, 
/**
 * Short human-friendly number within the project (`#3`).
 */
number: number, 
/**
 * tmux session name while running.
 */
terminal: string, 
/**
 * What the agent is doing right now, e.g. "Bash: cargo test".
 */
activity: string | null, 
/**
 * Claude Code's permission mode (`manual`, `acceptEdits`, `plan`, `auto`, ...)
 * as last seen; None until known or for harnesses without modes.
 */
permission_mode: string | null, 
/**
 * While a turn runs: when the agent last showed a sign of progress (a
 * hook, a transcript write), set once it has shown none for a while. It
 * may be stuck, or running something long and quiet.
 */
quiet_since: number | null, 
/**
 * While a usage limit stops it: when Stithy sends it on (unix seconds),
 * the limit's reset or a retry.
 */
resume_at: number | null, 
/**
 * The library agent it runs as (see [`crate::library`]).
 */
agent: string | null, 
/**
 * Its part in the task's workflow, e.g. `builder` or `reviewer`.
 */
role: string | null, 
/**
 * The plugin it develops (its id), in the collection that is its
 * project (role [`crate::collection::PLUGIN_DEV_ROLE`]).
 */
plugin_id: string | null, 
/**
 * It runs in a sandbox (see [`crate::sandbox`]): only its worktree is writable.
 */
sandboxed: boolean, 
/**
 * A chat over ACP rather than a terminal.
 */
chat: boolean, 
/**
 * Why not, when it was started without one (none for sessions started
 * before Stithy had a sandbox).
 */
unsandboxed: Unsandboxed | null, 
/**
 * Who started it when not a person, as a timeline actor
 * (`<plugin>:<label>`, e.g. `automations:Nightly`); `None`:
 * [`Self::user_id`] did.
 */
started_by: string | null, 
/**
 * How its agent ended, when Stithy saw it end (see [`exit_wrapper`]).
 */
exit: SessionExit | null, 
/**
 * The tokens it used and their cost, as its transcript last showed.
 */
spent: TokenUsage | null, created_at: number, updated_at: number, };


/**
 * A ready-made agent: who it is and what it may do.
 */
export type AgentSpec = { description: string, harness: HarnessId, 
/**
 * A profile of the person starting it, by name, for launch options.
 */
profile?: string | null, model?: string | null, 
/**
 * The mode it starts in, one of its harness's.
 */
mode?: string | null, access: Access, 
/**
 * Whether it runs sandboxed: as the project says, or not at all.
 */
sandbox: AgentSandbox, 
/**
 * Its instructions (Markdown), e.g. review guidelines.
 */
instructions: string, 
/**
 * Other library agents it can hand work to (Stithy's `run_subagent`
 * tool), whatever their harness and its own.
 */
subagents: Array<string>, 
/**
 * Plugin tools it doesn't get, of those the project's plugins offer:
 * a tool's name (`deploy_desk_deploy_status`) or a plugin's id for all of its.
 */
leave_out?: Array<string>, };


/**
 * One of a plugin's tools, by the name agents call it.
 */
export type AgentToolEntry = { 
/**
 * `<plugin>_<tool>`, `-` as `_`: what a `leave_out` list names.
 */
name: string, 
/**
 * Its name among the plugin's.
 */
tool: string, description: string, };


/**
 * A plugin's tools as agents in its projects get them (`GET /api/agent-tools`).
 */
export type AgentToolGroup = { 
/**
 * The plugin's id: in a `leave_out` list, all of its tools.
 */
plugin: string, name: string, 
/**
 * The projects it is used in; none: all.
 */
projects?: Array<ProjectId>, tools: Array<AgentToolEntry>, };


/**
 * How much of its context an agent uses, and how much of its account's plan
 * limits, as the harness last reported.
 */
export type AgentUsage = { 
/**
 * Tokens in the context now.
 */
context_tokens: number | null, context_window: number | null, 
/**
 * Subscription limits (Claude Code: the 5-hour session and the weekly
 * limits); empty when they don't apply, e.g. with an API key.
 */
limits: Array<UsageLimit>, };


/**
 * A part of Stithy's API a plugin's views may use, through the page's
 * bridge and as the person viewing them. A `write` (or `start`, `drive`)
 * scope also reads its part.
 */
export type ApiScope = "tasks.read" | "tasks.write" | "agents.read" | "agents.start" | "agents.drive" | "code.read" | "code.write" | "people.read" | "workflows.propose";


/**
 * Live updates pushed to web clients.
 */
export type AppEvent = { "type": "projects_changed" } | { "type": "runners_changed" } | { "type": "inbox_changed", user_id: UserId, } | { "type": "project_removed", project_id: ProjectId, } | { "type": "worktrees_changed", project_id: ProjectId, } | { "type": "worktree_changed", project_id: ProjectId, worktree_id: WorktreeId, } | { "type": "review_comments_changed", project_id: ProjectId, worktree_id: WorktreeId, } | { "type": "session", session: AgentSession, } | { "type": "session_usage", project_id: ProjectId, session_id: SessionId, usage: AgentUsage, } | { "type": "usage_recorded", project_id: ProjectId, task_id: TaskId | null, session_id: SessionId, } | { "type": "holds_changed", project_id: ProjectId | null, } | { "type": "session_removed", project_id: ProjectId, session_id: SessionId, } | { "type": "subrun", project_id: ProjectId, subrun: Subrun, } | { "type": "task", task: Task, } | { "type": "task_removed", project_id: ProjectId, task_id: TaskId, } | { "type": "task_activity", project_id: ProjectId, event: TaskEvent, } | { "type": "task_document", project_id: ProjectId, task_id: TaskId, name: string, version: number, } | { "type": "workflow_changed", project_id: ProjectId, } | { "type": "imports_changed", project_id: ProjectId, } | { "type": "task_rounds", project_id: ProjectId, task_id: TaskId, 
/**
 * The round reached the limit and the task went to a person.
 */
limit_reached: boolean, } | { "type": "task_pr_comments", project_id: ProjectId, task_id: TaskId, } | { "type": "assistant_changed", project_id: ProjectId, } | { "type": "library_changed", project_id: ProjectId | null, } | { "type": "question_answered", project_id: ProjectId, task_id: TaskId, question: string, answer: string, 
/**
 * What the agent said about the question, if anything.
 */
context?: string, 
/**
 * `user:<name>`.
 */
actor: string, } | { "type": "plugin_changed", plugin: string, project_id?: ProjectId, 
/**
 * What the plugin said (JSON).
 */
payload: unknown, };


/**
 * What the user applies of a proposed workflow change: as proposed (no
 * body), or as they changed it in the editor first (`workflow`).
 */
export type ApplyProposal = { workflow?: Workflow, };


/**
 * How a project's assistant runs, on the board and on its tasks.
 */
export type AssistantSettings = { harness: HarnessId, 
/**
 * Empty: the harness's (or profile's) default.
 */
model: string | null, 
/**
 * A launch profile of the project's owner, by name.
 */
profile: string | null, 
/**
 * The permission mode to start in.
 */
mode: string | null, 
/**
 * More instructions, e.g. how the team names tasks or what settles
 * agents' questions.
 */
instructions: string, };


export type AssistantView = { settings: AssistantSettings, 
/**
 * The latest conversation, running or not.
 */
session: AgentSession | null, proposal: WorkflowProposal | null, 
/**
 * What it proposed from the marketplace.
 */
market_proposal?: MarketplaceProposal, 
/**
 * The user may change the settings and apply proposals.
 */
can_manage: boolean, };


/**
 * What kind of thing a plugin did, for the audit.
 */
export type AuditKind = "change" | "start" | "request" | "grant" | "refused" | "tool" | "policy";


/**
 * Reads through a plugin on a day, with names.
 */
export type AuditReadRow = { day: string, plugin: string, plugin_name: string, actor: string, actor_id?: UserId, project: string, count: number, };


/**
 * One line of what plugins did, with names.
 */
export type AuditRow = { at: number, 
/**
 * Its id; none: the line is about no one plugin (the policy).
 */
plugin?: string, 
/**
 * Its name, or its id once removed; "" for none.
 */
plugin_name: string, 
/**
 * Whom it acted as, or who did it; "the server" for none.
 */
actor: string, actor_id?: UserId, kind: AuditKind, what: string, 
/**
 * The project's name; "" for none.
 */
project: string, result: string, };


export type AutomationChecksEvent = "failed" | "recovered";


/**
 * Whom an issue trigger's issues are assigned to.
 */
export type AutomationIssueAssignee = { "type": "unassigned" } | { "type": "user", id: UserId, };


export type AutomationRunEnd = "succeeded" | "failed";


export type BlockInfo = { block: WorkflowBlock, name: string, description: string, placement: BlockPlacementKind, 
/**
 * Only for new workflows ("New from blocks"), not into an existing one.
 */
new_only: boolean, };


/**
 * Something a block couldn't wire with confidence: look at it.
 */
export type BlockIssue = { state: string, node?: string, text: string, };


/**
 * Where a block was put: the columns around it, and the ids its columns
 * and nodes got.
 */
export type BlockPlace = { after: string, next?: string, back_to?: string, 
/**
 * The block's column and node ids → theirs in the workflow.
 */
states: { [key in string]: string }, nodes: { [key in string]: string }, 
/**
 * The text of the button that goes around the block, when it has one.
 */
skip?: string, 
/**
 * The nodes that button (and the arrivals it needs) are made of.
 */
skip_nodes?: Array<string>, };


/**
 * Where a block goes.
 */
export type BlockPlacement = { "after": string } | { "into": string };


export type BlockPlacementKind = "after" | "into";


export type BlockResult = { workflow: Workflow, issues: Array<BlockIssue>, 
/**
 * Where "Request changes" goes back to, if the block has one.
 */
back_to?: string, };


export type Board = { 
/**
 * The workflow shown (the one asked for, else the default), and its id.
 */
workflow: Workflow, workflow_id: WorkflowId, 
/**
 * All of the project's workflows, in order: to switch between, and for
 * the state names of tasks in the others.
 */
workflows: Array<ProjectWorkflow>, 
/**
 * All of the project's tasks; a task without a workflow of its own is
 * in the default one.
 */
tasks: Array<Task>, 
/**
 * Each task's latest review round, for the "Review 2/3" badge.
 */
rounds: Array<TaskRound>, };


/**
 * What happened to a task's branch, for the "Branch activity" trigger.
 */
export type BranchEvent = "behind" | "checks_failed" | "checks_passed";


/**
 * A call a plugin's view makes through the page's bridge: a request to
 * Stithy's API, made as the person viewing it.
 */
export type BridgeCall = { 
/**
 * The project the view shows; what the call reaches must be its. None:
 * a page outside projects (`home`, `settings`), which reaches what the
 * person may see.
 */
project?: ProjectId, 
/**
 * `GET`, `POST`, `PUT`, `PATCH` or `DELETE`.
 */
method: string, 
/**
 * The API's path without `/api`, with its query: `/tasks/<id>`,
 * `/projects/<id>/board?workflow=<id>`.
 */
path: string, body?: unknown, };


/**
 * A set of operations a harness may offer beyond the core calls (see `ops`).
 */
export type Capability = "screen" | "transcripts" | "subagents" | "hooks" | "waits" | "other";


/**
 * A category of the marketplace a plugin adds.
 */
export type CatalogCategory = { 
/**
 * Lowercase letters, digits and `-`; catalogs name it `<plugin>/<name>`.
 */
name: string, 
/**
 * What the marketplace calls it (`Automations`).
 */
label: string, 
/**
 * What its items are, in a sentence.
 */
about: string, 
/**
 * An item goes into a project, picked when adding it.
 */
project: boolean, 
/**
 * What the team library keeps of one of the plugin's things, and what
 * adding it from there does: said where it is saved and added (the
 * plugin answers `catalog-export`).
 */
shared?: string, };


/**
 * One thing a catalog offers, in each of its versions.
 */
export type CatalogEntry = { 
/**
 * For a plugin, its manifest's id.
 */
id: string, kind: EntryKind, name: string, description: string, author?: string, 
/**
 * For an item: the category a plugin adds (`automations/automation`).
 */
category?: string, 
/**
 * Part of the default set: a new server installs it.
 */
default: boolean, 
/**
 * Newest first or not: Stithy picks the newest it can run.
 */
versions: Array<CatalogVersion>, };


/**
 * A catalog, as the marketplace shows it.
 */
export type CatalogInfo = { 
/**
 * Its id (`stithy`); none while it couldn't be read.
 */
id?: string, name: string, 
/**
 * The folder or the address.
 */
location: string, 
/**
 * It is a folder on this server (the local copy, or one the config names).
 */
local: boolean, entries: number, 
/**
 * Why it couldn't be read.
 */
problem?: string, checked_at: number, 
/**
 * An organisation's, from its plugin policy.
 */
company: boolean, 
/**
 * A plugin collection's.
 */
collection?: PluginCollectionId, };


/**
 * One version of an entry.
 */
export type CatalogVersion = { version: string, 
/**
 * Its file, relative to the index.
 */
file: string, 
/**
 * The SHA-256 of the file, hex: a download that differs is refused.
 */
sha256: string, 
/**
 * A plugin's manifest, so what it brings and asks shows before it is
 * fetched.
 */
manifest?: Manifest, 
/**
 * A workflow's or block's: the kinds of node of plugins it uses
 * (`slack/post`), installed with it.
 */
needs?: Array<string>, 
/**
 * What changed, in a line or two.
 */
notes?: string, };


export type ChangeKind = "added" | "modified" | "deleted" | "renamed" | "untracked" | "type_changed";


export type Changes = { scope: ReviewScope, 
/**
 * The commit compared against.
 */
base: string, 
/**
 * What the base is, for display: a branch name or "HEAD".
 */
base_label: string, files: Array<FileChange>, commits: Array<Commit>, };


/**
 * A person's use of a notification channel plugin.
 */
export type ChannelPrefs = { on: boolean, 
/**
 * What it tells them about.
 */
kinds: NeedKinds, 
/**
 * What they filled in, by the channel's schema (where to send).
 */
settings: Record<string, unknown>, };


/**
 * How the last notice to a person's channel went.
 */
export type ChannelSent = { at: number, 
/**
 * Why it wasn't sent, if it wasn't.
 */
error: string | null, };


/**
 * A notification channel's part of the manifest.
 */
export type ChannelSpec = { 
/**
 * A person's settings for it (where to send: a name, a channel, an
 * address), as a JSON Schema object like a kind's.
 */
schema?: Record<string, unknown>, };


/**
 * A notification channel plugin, as a person sets it up.
 */
export type ChannelView = { 
/**
 * Its plugin's id: the key in the settings' `channels`.
 */
id: string, name: string, 
/**
 * What a person fills in (a JSON Schema object).
 */
schema: Record<string, unknown> | null, 
/**
 * How the last notice to it went, since the server started.
 */
last: ChannelSent | null, };


/**
 * A conversation as the web UI shows it.
 */
export type Chat = { 
/**
 * Whether the transcript file was found.
 */
available: boolean, items: Array<ChatItem>, 
/**
 * What a session without a terminal asks permission for, with the
 * agent's options.
 */
permission: PermissionPrompt | null, };


/**
 * An image in a transcript: the entry that holds it and which of its images.
 */
export type ChatImage = { entry: string, index: number, };


/**
 * One entry of a conversation as the web UI renders it, read from the
 * harness's own transcript.
 */
export type ChatItem = { "kind": "user", text: string, ts: string | null, 
/**
 * Images sent with the message, kept in the transcript.
 */
images?: Array<ChatImage>, } | { "kind": "assistant", text: string, ts: string | null, } | { "kind": "thinking", text: string, } | { "kind": "tool", id: string, name: string, 
/**
 * One-line description, e.g. the command or file path.
 */
summary: string | null, input: unknown, 
/**
 * `None` while the tool runs.
 */
output: string | null, is_error: boolean, 
/**
 * The harness's id of a sub-agent this tool started.
 */
subagent: string | null, ts: string | null, } | { "kind": "notice", text: string, error: boolean, };


/**
 * A plugin in a collection: its folder and what its manifest says.
 */
export type CollectionPlugin = { 
/**
 * The folder, which is the plugin's id.
 */
id: string, name: string, version: string, description: string, 
/**
 * What's wrong with its manifest, if it can't be read.
 */
problem?: string, 
/**
 * On the collection's main branch: released at least once.
 */
released: boolean, 
/**
 * The version released last (its version on main).
 */
released_version?: string, 
/**
 * The person looking develops it (a branch of theirs for it); its
 * name and version are then their branch's.
 */
developing: boolean, 
/**
 * They see their working copy instead of the installed version.
 */
live: boolean, 
/**
 * Why only the server can run it, for everyone (none: a person can,
 * for themselves).
 */
server_only?: string, 
/**
 * Commits on the person's branch that main doesn't have.
 */
unreleased: number, 
/**
 * Merging main into their branch conflicts in these files (its agent
 * is asked to merge).
 */
conflict?: Array<string>, 
/**
 * Its working copy is installed for everyone to try.
 */
trial?: CollectionTrial, };


export type CollectionRemote = { url: string, };


/**
 * A plugin tried on the server: by whom, and why its last install failed.
 */
export type CollectionTrial = { by: string, problem?: string, };


/**
 * A collection as one person sees it.
 */
export type CollectionView = { 
/**
 * Its plugins: those on its main branch, and those the person looking
 * develops.
 */
plugins: Array<CollectionPlugin>, 
/**
 * Who it is for, in words: "Only you", "Everyone", the group's or the project's name.
 */
scope_name: string, 
/**
 * They may connect it, share it and remove it (who made it, or an admin).
 */
can_manage: boolean, id: PluginCollectionId, name: string, 
/**
 * The project its repository is the folder of: its sessions are that
 * project's.
 */
project_id: ProjectId, 
/**
 * Where it is pushed to and fetched from; none: on this server alone.
 */
remote: string | null, 
/**
 * Who it is for: one person, else everyone (neither of the others), a
 * group, or one project's members.
 */
owner_id: UserId | null, group_id: UserGroupId | null, scope_project_id: ProjectId | null, created_by: UserId | null, 
/**
 * The deploy key's public half (`ssh-ed25519 …`), to add on the remote.
 */
deploy_key: string, 
/**
 * The remote takes pushes with the deploy key (a read-only key: the
 * plugins can be installed, not developed).
 */
writable: boolean, created_at: number, };


/**
 * What a declared table's column holds; every column may be empty (null).
 */
export type ColumnType = "text" | "int" | "real" | "bool" | "json" | "bytes";


export type CommandRun = { id: CommandRunId, task_id: TaskId, 
/**
 * The workflow node that started it.
 */
node_id: string, 
/**
 * The name its triggers pick it by, e.g. `tests`.
 */
name: string, command: string, state: CommandRunState, exit_code: number | null, 
/**
 * It ran longer than its step allows.
 */
timed_out: boolean, 
/**
 * Its log, saved as one of the task's outputs.
 */
output_id: OutputId | null, started_at: number, ended_at: number | null, };


export type CommandRunId = string;


export type CommandRunState = "running" | "succeeded" | "failed" | "stopped" | "interrupted";


/**
 * What happens with a comment: the agent recommends it, the user decides it.
 */
export type CommentAction = "change" | "reply" | "skip";


/**
 * What the user decides about a comment.
 */
export type CommentDecision = { 
/**
 * None: undecided again (the agent's recommendation applies).
 */
action?: CommentAction, reply?: string, };


export type Commit = { id: string, short_id: string, summary: string, 
/**
 * The message after the summary line, trimmed; empty if there is none.
 */
body: string, author: string, time: number, 
/**
 * On a remote-tracking branch already: rewriting it needs a force push.
 */
pushed: boolean, };


/**
 * A catalog of the organisation's, at an address, signed by its key.
 */
export type CompanyCatalog = { name: string, 
/**
 * `https://…`: where `index.json` and `index.json.sig` are.
 */
url: string, 
/**
 * The public key it is signed by, as `stithyd plugin key` prints it.
 */
key: string, 
/**
 * "4F2A…91C0", filled in when shown.
 */
fingerprint: string, };


export type ComposeFinish = "done" | "pull_request";


export type ComposePlan = "none" | "plan";


export type ComposeReview = "none" | "yours" | "ai";


/**
 * A workflow from blocks: Backlog, the planning, Building, the review, the
 * finish. With none of them it is the simple kanban, where nothing is
 * automated.
 */
export type Composition = { plan: ComposePlan, review: ComposeReview, finish: ComposeFinish, 
/**
 * Runs every agent it starts; default Claude Code.
 */
harness?: HarnessId, };


/**
 * One way a decision can go: its edges go on by its name.
 */
export type DecisionChoice = { 
/**
 * a-z, 0-9, _ or -; not done, failed, yes or no.
 */
name: string, 
/**
 * What the canvas and the activity call it; default the name.
 */
label?: string, 
/**
 * When to take it, in words: what the agent is told.
 */
when?: string, };


/**
 * A plugin someone lets act as them.
 */
export type Delegation = { plugin: string, name: string, scopes: Array<ApiScope>, 
/**
 * What it may ask at most.
 */
may_ask: Array<ApiScope>, since: number, };


export type DelegationBody = { 
/**
 * What the plugin may do as the person; empty: nothing (taken back).
 */
scopes: Array<ApiScope>, };


/**
 * Where a plugin's working copy is, for the one who develops it.
 */
export type DevVersion = { 
/**
 * Names its files: `/plugins/<id>/dev/<token>/<file>`.
 */
token: string, 
/**
 * The worktree it is in: a change there reloads its views.
 */
worktree_id: WorktreeId, collection_id: PluginCollectionId, 
/**
 * Why its WebAssembly doesn't run, if it doesn't.
 */
problem?: string, };


/**
 * Which side of a diff a comment is on: the line as it was, or as it is now.
 */
export type DiffSide = "old" | "new";


export type DirEntry = { name: string, 
/**
 * Relative to the worktree.
 */
path: string, dir: boolean, size: number, 
/**
 * Ignored by git (build output and the like).
 */
ignored: boolean, };


export type DirListing = { path: string, parent: string | null, roots: Array<string>, 
/**
 * Folders inside, without those already added as projects.
 */
entries: Array<FolderEntry>, 
/**
 * The listed folder is a repository that is not a project yet.
 */
can_add: boolean, };


export type DocumentId = string;


export type DocumentSummary = { name: string, version: number, author: string, created_at: number, };


/**
 * What becomes of a part.
 */
export type Effect = "breaks" | "disappears" | "stays";


/**
 * What an entry holds.
 */
export type EntryKind = "plugin" | "workflow" | "block" | "item";


/**
 * What a project's owners set.
 */
export type EscalationSettings = { 
/**
 * Tell the owners when nobody acted within this many minutes; none: never.
 */
after_min: number | null, };


export type FileChange = { path: string, 
/**
 * The previous path of a renamed file.
 */
old_path: string | null, kind: ChangeKind, additions: number, deletions: number, binary: boolean, };


export type FileContent = { path: string, size: number, binary: boolean, too_large: boolean, content: string | null, };


export type FileDiff = { diff: string, truncated: boolean, };


export type FilterChoice = { value: string, label: string, };


/**
 * A filter a tracker's connections may set on the issues they import
 * (a forge's assignee): a text, or one of its `choices`.
 */
export type FilterField = { 
/**
 * Lowercase letters, digits and `_`: its key in the options' `filters`.
 */
key: string, label: string, hint: string, placeholder: string, 
/**
 * What a connection has when it sets none (a choice's value).
 */
default: string, 
/**
 * The values it may have, in order; none: any text.
 */
choices: Array<FilterChoice>, };


/**
 * A command-line flag a profile may add.
 */
export type FlagSpec = { flag: string, 
/**
 * Takes one value.
 */
value: boolean, help: string, };


/**
 * A project's flow (an automation's): its triggers and steps, wired.
 */
export type Flow = { nodes: Array<FlowNode>, edges: Array<FlowEdge>, };


/**
 * Where a flow runs.
 */
export type FlowContext = "task" | "project";


export type FlowEdge = { from: string, to: string, 
/**
 * How `from` has to end for this edge to go on; "then" when left out.
 */
on: FlowOutcome, };


export type FlowNode = { id: string, 
/**
 * The state (group) this node belongs to, or `"*"` for every state;
 * empty in a project's flow, which has no states.
 */
state: string, 
/**
 * Display name; buttons show it as their caption.
 */
label?: string | null, 
/**
 * Position inside its group, for the editor.
 */
x: number, y: number, 
/**
 * For a trigger: only while the task is in one of these stages of the
 * node's state (a button shows only then). "Task entered" with stages
 * fires when the task arrives in one of them.
 */
stages?: Array<string>, } & ({ "type": "button", 
/**
 * Ask the user for text (available to templates as `{{input}}`).
 */
input?: InputSpec | null, 
/**
 * Who presses it: people on the task page, agents through their
 * Stithy tools, or both.
 */
by: PressedBy, } | { "type": "entered", 
/**
 * Only when the task came from one of these states, or stages of a
 * state (`state:stage`).
 */
from?: Array<string>, } | { "type": "agent_finished", 
/**
 * Only an agent with this role (see `StartSession::role`).
 */
role?: string | null, } | { "type": "agent_failed", 
/**
 * Only an agent with this role (see `StartSession::role`).
 */
role?: string | null, } | { "type": "agent_waiting", role?: string | null, } | { "type": "session_exited", role?: string | null, } | { "type": "spawned_done" } | { "type": "issue_closed" } | { "type": "issue_commented" } | { "type": "pull_request", on: Array<PrEvent>, } | { "type": "branch", on: Array<BranchEvent>, } | { "type": "waited", minutes: number, } | { "type": "ensure_worktree", 
/**
 * Template for the worktree/branch name; default `task-{{task.number}}-{{task.slug}}`.
 */
name?: string | null, base?: string | null, } | { "type": "start_session", harness: HarnessId, 
/**
 * Template of the first prompt.
 */
prompt: string, model?: string | null, 
/**
 * Name of the project owner's profile to start it with.
 */
profile?: string | null, 
/**
 * The mode to start in, over the profile's (Claude Code's permission
 * modes; pi's default or plan).
 */
mode?: string | null, 
/**
 * A library agent to start: its instructions, skills, MCP servers and
 * access, and its harness, model, profile and mode where the step
 * leaves them open.
 */
agent?: string | null, 
/**
 * Its part in the task, e.g. `builder` or `reviewer`: later steps and
 * triggers can pick it by role.
 */
role?: string | null, 
/**
 * Template of a prompt for the task's running session with the role,
 * if there is one: it gets this instead of a new session starting.
 */
follow_up?: string | null, 
/**
 * What follows goes on once the agent's turn ends (Then), or it
 * fails or exits (If it fails), not as soon as it has started.
 */
wait?: boolean | null, 
/**
 * Plugin tools its agent doesn't get, beside those its library agent
 * leaves out: a tool's name or a plugin's id.
 */
leave_out?: Array<string>, } | { "type": "send_prompt", prompt: string, role?: string | null, 
/**
 * Send to the same session at most this often, e.g. one reminder.
 */
at_most?: number | null, } | { "type": "set_mode", mode: string, role?: string | null, } | { "type": "capture_document", name: string, role?: string | null, } | { "type": "stop_sessions", role?: string | null, } | { "type": "record_round", loop: string, verdict: Verdict, limit?: number | null, then?: string | null, 
/**
 * The stage of `then` to hand over to; default its first.
 */
then_stage?: string | null, } | { "type": "commit", message?: string | null, } | { "type": "push", 
/**
 * Default `origin`.
 */
remote?: string | null, } | { "type": "open_pull_request", 
/**
 * Templates; the title defaults to the task's, the body to its summary.
 */
title?: string | null, body?: string | null, 
/**
 * The branch to merge into; default the repository's default branch.
 */
base?: string | null, draft: boolean, command?: string | null, } | { "type": "run_command", command: string, 
/**
 * Default [`DEFAULT_COMMAND_MINUTES`].
 */
timeout_minutes?: number | null, } | { "type": "set_ticket_status", status: string, } | { "type": "post_replies" } | { "type": "set_stage", stage: string, } | { "type": "move_to", to: string, stage?: string, } | { "type": "checks_passed", 
/**
 * What the refusal says; else the gate's own words.
 */
message?: string, 
/**
 * When it can't tell (no forge, unreachable, too slow): let the
 * task through instead of refusing.
 */
let_through: boolean, } | { "type": "require", value: string, test: FlowTest, pattern: string, not: boolean, message?: string, } | { "type": "decide", 
/**
 * Template: what to judge.
 */
prompt: string, choices: Array<DecisionChoice>, harness: HarnessId, model?: string | null, profile?: string | null, 
/**
 * A library agent to judge with.
 */
agent?: string | null, } | { "type": "decide_by_script", command: string, choices: Array<DecisionChoice>, 
/**
 * Default [`DEFAULT_COMMAND_MINUTES`].
 */
timeout_minutes?: number | null, } | { "type": "if", value: string, test: FlowTest, pattern: string, } | { "type": "schedule", cron: string, } | { "type": "issue", on: Array<IssueEvent>, 
/**
 * Only issues of this import source; none: any.
 */
source?: ImportSourceId, 
/**
 * Only issues with one of these labels (`*` matches any text, as in `area/*`); none: any.
 */
labels: Array<string>, 
/**
 * Not issues with any of these labels.
 */
not_labels: Array<string>, 
/**
 * Only issues whose title or description matches this regular expression (in any case).
 */
matches?: string, 
/**
 * Only issues assigned so; none: anyone's.
 */
assignee?: AutomationIssueAssignee, } | { "type": "manual", 
/**
 * What it asks for, e.g. "The bug report"; none: it asks nothing.
 */
ask?: string, } | { "type": "checks", 
/**
 * The branch; empty: the project's default branch.
 */
branch: string, on: Array<AutomationChecksEvent>, } | { "type": "finished", 
/**
 * None only while paused (e.g. added from the team library): it has to be picked to resume.
 */
automation?: string, on: Array<AutomationRunEnd>, } | { "type": "tag", pattern: string, remote?: string, } | { "type": "webhook" } | { "type": "branch_pushed", branch: string, remote?: string, } | { "type": "create_task", title: string, description: string, labels: Array<string>, workflow?: WorkflowId | null, state?: string | null, } | { "type": "ask_assistant", prompt: string, });


/**
 * How a node ended, and so which of its edges go on.
 *
 * Saved as a word: `done`, `failed`, `yes`, `no`, or the name of the way a
 * decision took (any other word).
 */
export type FlowOutcome = "done" | "failed" | "yes" | "no" | (string & {});


/**
 * What an `If` tests its text for.
 */
export type FlowTest = "contains" | "matches" | "empty";


export type FolderEntry = { name: string, path: string, is_repo: boolean, };


/**
 * A field of a connection's form, as a tracker plugin describes it.
 */
export type FormField = { label: string, hint: string, placeholder: string, 
/**
 * What a new connection starts with; an address left empty is this one.
 */
default: string, required: boolean, 
/**
 * Several lines (a query).
 */
multiline: boolean, 
/**
 * An email address.
 */
email: boolean, 
/**
 * In a fixed-width font (code, a repository).
 */
code: boolean, };


/**
 * What one gate said about a move into its state.
 */
export type GateVerdict = { 
/**
 * The gate's node.
 */
node: string, name: string, passed: boolean, 
/**
 * It couldn't tell (no forge, unreachable, too slow), and refused or,
 * set so, let the task through.
 */
unsure: boolean, 
/**
 * Why it said no (or couldn't tell); what passing ones saw, if anything.
 */
reason?: string, };


export type GitStatus = { branch: string | null, upstream: string | null, ahead: number, behind: number, 
/**
 * Tracked files with staged or unstaged changes.
 */
changed: number, untracked: number, conflicted: number, };


/**
 * What Stithy knows about a harness without running it: its name, its
 * program, its modes and what it can do. A harness's adapter brings it.
 */
export type HarnessDescriptor = { id: HarnessId, 
/**
 * "Claude Code".
 */
name: string, 
/**
 * Where space is short: "Claude".
 */
short_name: string, 
/**
 * The program it runs, found on the account's PATH.
 */
program: string, 
/**
 * The modes an agent can start in, in the order to offer them.
 */
modes: Array<ModeSpec>, mode_switch: ModeSwitch, 
/**
 * Other harnesses' mode names and the mode they mean here, for
 * workflows that name one mode for whichever agent runs.
 */
mode_aliases: { [key in string]: string }, 
/**
 * The mode a planner starts in when the workflow names none: its own
 * plan mode, if it has one (omp's).
 */
plan_mode: string | null, 
/**
 * What its thinking option is called: "Effort" (Claude Code), "Thinking".
 */
thinking_label: string, 
/**
 * Values of its thinking option, if it has one.
 */
thinking_levels: Array<string>, 
/**
 * The flags a profile may add.
 */
flags: Array<FlagSpec>, 
/**
 * A profile may add settings to its `--settings` JSON (Claude Code).
 */
settings: boolean, 
/**
 * Its agents have their own tool for asking the user, which Stithy takes
 * over (Claude Code's `AskUserQuestion`); the others get Stithy's `ask_user`.
 */
asks_natively: boolean, 
/**
 * It asks permission on screen, answered with Enter or Escape.
 */
permission_prompts: boolean, 
/**
 * Images sent with a prompt are pasted into it rather than listed.
 */
pastes_images: boolean, 
/**
 * Only offered in the tutorial's example project (the demo agent).
 */
tutorial_only: boolean, 
/**
 * How Stithy talks to its agents: a terminal program, or a conversation
 * over the Agent Client Protocol.
 */
transport: Transport, 
/**
 * A terminal harness that can run as a chat too; its sessions
 * are chats unless one picks the terminal.
 */
chat: boolean, 
/**
 * The modes of its chats: Stithy's four, filled by Stithy.
 */
chat_modes: Array<ModeSpec>, 
/**
 * What Settings should say about it, e.g. that the agent approves its
 * own tools and the sandbox is what holds it.
 */
caveat: string | null, 
/**
 * What it offers beyond the core calls (launch, hooks, models): each
 * is a set of operations (`ops`) Stithy asks it through `call`.
 */
capabilities: Array<Capability>, 
/**
 * Where it comes in lists when the server prefers none: lower first;
 * those without one after them, by name.
 */
order?: number, };


/**
 * Which harness runs an agent: `claude`, `pi`, `omp`, `demo`, or one a
 * plugin brings. What it can do is in its [`crate::HarnessDescriptor`].
 */
export type HarnessId = string;


export type HarnessInfo = { harness: HarnessId, installed: boolean, path: string | null, version: string | null, };


/**
 * A harness: what it is, and whether it is installed for the user's account.
 */
export type HarnessListing = { descriptor: HarnessDescriptor, harness: HarnessId, installed: boolean, path: string | null, version: string | null, };


/**
 * A field the tracker changed while the task had its own value.
 */
export type HeldValue = { field: SyncedField, 
/**
 * The tracker's: the title, the description, or the assignee's name
 * (empty: nobody, or nobody here).
 */
value: string, };


/**
 * What a person can do about a hold: one of its plugin's views, opened in a dialog.
 */
export type HoldAction = { label: string, view: string, };


/**
 * A hook a plugin offers.
 */
export type HookSpec = { 
/**
 * Lowercase letters, digits and `_`.
 */
name: string, 
/**
 * What it is asked and what an answer does.
 */
description: string, };


/**
 * Another plugin's hook a plugin implements.
 */
export type HookUse = { plugin: string, hook: string, };


/**
 * What a source imports, stored as JSON.
 */
export type ImportOptions = { 
/**
 * The tracker's filters by their key ([`TrackerInfo::filters`]), as
 * the connection sets them: only those it has, never empty.
 */
filters: { [key in string]: string }, 
/**
 * Create tasks from issues (off: a forge's pull requests only).
 */
issues: boolean, 
/**
 * Forges: link pull/merge requests of task branches.
 */
pull_requests: boolean, };


/**
 * A person a source's tracker named (an assignee or comment author), and
 * the Stithy user they are.
 */
export type ImportPerson = { source_id: ImportSourceId, external_id: string, name: string, login: string | null, user_id: UserId | null, 
/**
 * None: not matched (or, with a user of None and `Hand`, set to nobody).
 */
matched_by: MatchedBy | null, seen_at: number, };


/**
 * A tracker the project imports tasks from (and, for forges, finds pull requests in).
 */
export type ImportSource = { id: ImportSourceId, project_id: ProjectId, 
/**
 * The tracker plugin that serves it ([`TrackerInfo::id`]).
 */
tracker: string, name: string, 
/**
 * Jira: the site (`https://acme.atlassian.net`); forges: the API host.
 */
base_url: string, 
/**
 * Who signs in, where the tracker asks (Jira Cloud's email); else
 * empty, and the token is sent alone.
 */
username: string, 
/**
 * The token is write-only: clients only learn whether one is stored.
 */
has_token: boolean, 
/**
 * Jira: JQL. Forges: the repository, `owner/repo` or `group/project`.
 */
query: string, options: ImportOptions, 
/**
 * Workflow state new tasks start in; None means the workflow's initial state.
 */
target_state: string | null, 
/**
 * Which workflow its tasks go to: the first rule that matches an item;
 * none matches, the project's default.
 */
workflow_rules: Array<WorkflowRule>, 
/**
 * New names for the tracker's labels, the first that matches.
 */
label_map: Array<LabelRename>, 
/**
 * Copy the tracker's labels onto the tasks.
 */
import_labels: boolean, 
/**
 * Added to every imported task, e.g. `jira`.
 */
extra_labels: Array<string>, 
/**
 * 0 syncs only on demand.
 */
poll_minutes: number, enabled: boolean, last_sync_at: number | null, 
/**
 * Summary of the last successful sync, e.g. "2 new, 1 updated".
 */
last_result: string | null, last_error: string | null, 
/**
 * What the last sync that found anything found, and when: a later
 * "Up to date" doesn't hide that a sync just brought something.
 */
last_change: string | null, last_change_at: number | null, created_at: number, updated_at: number, };


export type ImportSourceId = string;


/**
 * A source as the client sends it.
 */
export type ImportSourceInput = { 
/**
 * The tracker plugin that serves it ([`stithy_core::TrackerInfo::id`]).
 */
tracker: string, name: string, base_url: string, username: string, 
/**
 * None keeps the stored token, "" removes it.
 */
token?: string, query: string, options: ImportOptions, target_state: string | null, 
/**
 * Which workflow items go to; the first that matches.
 */
workflow_rules: Array<WorkflowRule>, 
/**
 * New names for the tracker's labels and issue types.
 */
label_map: Array<LabelRename>, import_labels: boolean, extra_labels: Array<string>, poll_minutes: number, enabled: boolean, };


export type ImportSources = { sources: Array<ImportSource>, 
/**
 * Those nothing on this server serves: shown, not synced.
 */
unserved: Array<UnservedSource>, 
/**
 * Every tracker there is a plugin for, on or not, as its plugin describes it.
 */
trackers: Array<TrackerInfo>, 
/**
 * Those whose plugin is on and may be used: a new connection can use only these.
 */
ready: Array<string>, 
/**
 * The last webhook delivery of those that got one since the server started.
 */
deliveries: Array<WebhookSeen>, 
/**
 * Those whose syncs fail: how many in a row, since when.
 */
failing: Array<SourceFailing>, 
/**
 * From the project's `origin` remote, to prefill a new forge source.
 */
suggestion: ImportSuggestion | null, };


/**
 * What the project's git remote suggests for a new forge source.
 */
export type ImportSuggestion = { tracker: string, base_url: string, repo: string, };


/**
 * Where the tracker sends a source's webhook deliveries, and the secret
 * they carry; for those who set the source up.
 */
export type ImportWebhook = { 
/**
 * The address's path on this server (`/api/hooks/connections/<id>`).
 */
path: string, secret: string, };


export type Inbox = { 
/**
 * The newest first.
 */
items: Array<InboxItem>, unread: number, };


/**
 * One thing a person was told, in the app's list (the bell).
 */
export type InboxItem = { 
/**
 * What it is about: the same again replaces it.
 */
key: string, project_id: ProjectId | null, title: string, body: string, 
/**
 * A path in Stithy; empty when what it led to was deleted.
 */
url: string, at: number, read: boolean, };


export type InputSpec = { label: string, required: boolean, placeholder?: string | null, };


export type InstallRequest = { 
/**
 * The catalog's id.
 */
catalog: string, id: string, 
/**
 * None: the newest this Stithy runs.
 */
version?: string, 
/**
 * The person saw what it asks and allows it all.
 */
allow: boolean, };


/**
 * Something a tracker sync saw on an imported issue.
 */
export type IssueEvent = "imported" | "closed" | "commented";


/**
 * Whether a tracker's issues become tasks.
 */
export type IssueImport = "always" | "optional" | "never";


/**
 * A comment's file diff as it was when the comment was written.
 */
export type KeptDiff = { diff: string, 
/**
 * The comment's lines then: they may have moved since.
 */
line: number, end_line: number | null, };


/**
 * What a kind of node is, as the add menu groups them.
 */
export type KindGroup = "trigger" | "action" | "move" | "gate";


/**
 * A kind of node, as the editors offer it.
 */
export type KindInfo = { 
/**
 * The node's `type`.
 */
id: string, group: KindGroup, 
/**
 * Where it may be used.
 */
contexts: Array<FlowContext>, label: string, 
/**
 * What it does, for the add menu and the inspector.
 */
hint: string, 
/**
 * The plugin that brings it; none: Stithy's own.
 */
plugin?: string, 
/**
 * That plugin's name, for "from …" in the add menu.
 */
plugin_name?: string, 
/**
 * A plugin's kind: its settings as a JSON Schema object, for the form.
 */
schema?: Record<string, unknown>, 
/**
 * A step that can fail, so it has "If it fails" beside "Then". Most
 * steps only change Stithy's own things and hardly ever fail; when one
 * does, the chain stops and says so, and a person or the assistant
 * steps in.
 */
can_fail: boolean, };


/**
 * A kind of node a plugin brings.
 */
export type KindSpec = { 
/**
 * Its id within the plugin (`pr_approved`).
 */
id: string, 
/**
 * `action` (a step) or `gate`.
 */
group: KindGroup, label: string, hint: string, 
/**
 * Where it may be used; by default a step anywhere, a gate in workflows.
 */
contexts?: Array<FlowContext>, 
/**
 * A step that can fail (it calls a service, an agent may give up): it
 * gets "If it fails" in the editors. Without it, only "Then".
 */
can_fail?: boolean, 
/**
 * Its settings, as a JSON Schema object (`properties` of strings,
 * numbers, booleans and choices); the editors draw a form from it.
 */
schema?: Record<string, unknown>, };


/**
 * Who may read something (a file, a plugin's entry), by where the model
 * that reads it runs (a person in the project reads it all). Ordered from
 * open to closed.
 */
export type Label = "public" | "internal" | "confidential" | "restricted";


/**
 * `[label_policy]`: the organisation's rules for labels, which projects
 * can't loosen: the floor and what models may read apply to whatever
 * carries a label (a plugin's entries through `labels`).
 */
export type LabelPolicy = { 
/**
 * The most open label anything may have: a project's default and an
 * entry's own label are raised to it.
 */
min_label: Label, 
/**
 * The most closed label models in the cloud read (stricter than the
 * core's internal), and those on the organisation's servers.
 */
cloud_reads_up_to?: Label, on_prem_reads_up_to?: Label, };


/**
 * How many tasks had the label.
 */
export type LabelRemoved = { tasks: number, };


/**
 * A tracker's label, or issue type, as a label here: e.g. the issue type
 * `Story` as `type::story`.
 */
export type LabelRename = { field: RuleField, 
/**
 * The tracker's name, compared without regard to case.
 */
from: string, 
/**
 * The label here; empty leaves a label out (an issue type gives none
 * unless named).
 */
to: string, };


/**
 * A new name, description, or both.
 */
export type LibraryChange = { name?: string, description?: string, };


/**
 * An entry of the library.
 */
export type LibraryEntry = { id: TemplateId, kind: LibraryKind, name: string, description: string, 
/**
 * The column names it holds.
 */
columns: Array<string>, updated_at: number, 
/**
 * The user may rename or remove it.
 */
can_edit: boolean, 
/**
 * Not the user's own: one shared in the team library.
 */
shared: boolean, };


/**
 * An entry as a file, to carry it to another server.
 */
export type LibraryFile = { 
/**
 * The file format's version: 1.
 */
stithy_team_library: number, kind: LibraryKind, name: string, description: string, 
/**
 * The entry's JSON, as the library keeps it.
 */
spec: unknown, };


/**
 * A file to add as an entry.
 */
export type LibraryImport = { file: LibraryFile, 
/**
 * Its name here; the file's when left out.
 */
name?: string, 
/**
 * Takes the place of the user's entry of that name.
 */
replace?: boolean, };


export type LibraryInput = { name: string, description: string, harness: HarnessId, 
/**
 * A profile of the person starting it, by name, for launch options.
 */
profile?: string | null, model?: string | null, 
/**
 * The mode it starts in, one of its harness's.
 */
mode?: string | null, access: Access, 
/**
 * Whether it runs sandboxed: as the project says, or not at all.
 */
sandbox: AgentSandbox, 
/**
 * Its instructions (Markdown), e.g. review guidelines.
 */
instructions: string, 
/**
 * Other library agents it can hand work to (Stithy's `run_subagent`
 * tool), whatever their harness and its own.
 */
subagents: Array<string>, 
/**
 * Plugin tools it doesn't get, of those the project's plugins offer:
 * a tool's name (`deploy_desk_deploy_status`) or a plugin's id for all of its.
 */
leave_out?: Array<string>, };


export type LibraryItemId = string;


/**
 * An agent as one user sees it.
 */
export type LibraryItemView = { 
/**
 * The user may change or delete it.
 */
editable: boolean, 
/**
 * A project agent with the same name replaces this global one there.
 */
overridden: boolean, id: LibraryItemId, 
/**
 * The project it belongs to; none for the global library.
 */
project_id: ProjectId | null, name: string, created_by: UserId, created_at: number, updated_at: number, description: string, harness: HarnessId, 
/**
 * A profile of the person starting it, by name, for launch options.
 */
profile?: string | null, model?: string | null, 
/**
 * The mode it starts in, one of its harness's.
 */
mode?: string | null, access: Access, 
/**
 * Whether it runs sandboxed: as the project says, or not at all.
 */
sandbox: AgentSandbox, 
/**
 * Its instructions (Markdown), e.g. review guidelines.
 */
instructions: string, 
/**
 * Other library agents it can hand work to (Stithy's `run_subagent`
 * tool), whatever their harness and its own.
 */
subagents: Array<string>, 
/**
 * Plugin tools it doesn't get, of those the project's plugins offer:
 * a tool's name (`deploy_desk_deploy_status`) or a plugin's id for all of its.
 */
leave_out?: Array<string>, };


export type LibraryKind = "workflow" | "block";


/**
 * A workflow to save, or columns of it for a block.
 */
export type LibrarySave = { kind: LibraryKind, name: string, description?: string, workflow: Workflow, 
/**
 * For a block: its first and last column.
 */
first?: string, last?: string, 
/**
 * Takes the place of the user's entry of that name; without it a taken
 * name is refused.
 */
replace?: boolean, 
/**
 * Only say what saving would leave behind; save nothing.
 */
dry_run?: boolean, };


/**
 * An entry as saved, and what of the columns stays in their workflow.
 */
export type LibrarySaved = { entry?: LibraryEntry, issues: Array<BlockIssue>, };


/**
 * Where to use an entry: a template in a project, a block in a workflow.
 */
export type LibraryUse = { 
/**
 * The project it's for (the tutorial's runs it with the demo agent).
 */
project?: ProjectId, 
/**
 * For a block: the workflow it goes into, after which column, and where
 * Request changes goes back to (else the nearest column that builds).
 */
workflow?: Workflow, after?: string, back_to?: string, };


/**
 * What a task link points at.
 */
export type LinkKind = "pull_request" | "ticket";


/**
 * A session's runner, as its page shows it.
 */
export type Machine = { name: string, online: boolean, };


/**
 * A plugin just made: its id, and the project its sessions belong to.
 */
export type MadePlugin = { id: string, project_id: ProjectId, };


/**
 * `stithy-plugin.toml`: who the plugin is and what it brings.
 */
export type Manifest = { 
/**
 * Lower case letters, digits and `-`: the first half of its kinds' ids
 * (`github/pr_approved`).
 */
id: string, name: string, version: string, description: string, author?: string, 
/**
 * Where the marketplace lists it, one category; left out, it follows
 * from what it brings (a harness, a tracker, a channel, steps, a board
 * view, tools: `categoryOf` in the web's marketplace).
 */
category?: PluginCategory, 
/**
 * The kinds of node it brings: steps and gates.
 */
kinds: Array<KindSpec>, permissions: Permissions, 
/**
 * It is a coding agent's harness (world `harness`) instead of bringing kinds.
 */
harness: boolean, 
/**
 * It is a tracker (world `tracker`): which, and how its connections
 * are filled in.
 */
tracker?: TrackerInfo, 
/**
 * It is a notification channel (world `channel`): what each person who
 * uses it fills in.
 */
channel?: ChannelSpec, 
/**
 * The tools it offers coding agents (world `tool`).
 */
tools: Array<ToolSpec>, 
/**
 * What it shows in Stithy's pages: a board view, a tab on a task, a
 * page of a project. Any plugin may bring them.
 */
views: Array<ViewSpec>, 
/**
 * It is long-lived (world `app`): one `call(op, request)` answers its
 * events, timers, webhooks, hooks, what agents start with, and its
 * steps, gates, tools and views' calls.
 */
app: boolean, 
/**
 * Tables it keeps in the server's database, made from this
 * description on either backend (an app).
 */
tables: Array<TableSpec>, 
/**
 * It ships its own SQL (`migrations/sqlite/*.sql` and
 * `migrations/postgres/*.sql` in its package) and sends SQL (an app).
 */
sql: boolean, 
/**
 * Hooks it offers other plugins: they implement them to change or
 * refuse what it does.
 */
hooks: Array<HookSpec>, 
/**
 * Other plugins' hooks it implements.
 */
implements: Array<HookUse>, 
/**
 * What other plugins may ask of it (`hooks.send`): answered by its
 * `request` op.
 */
requests: Array<HookSpec>, 
/**
 * Other plugins' requests it sends.
 */
sends: Array<RequestUse>, 
/**
 * The version of Stithy's plugin interface it is made for (`0.1`):
 * before 1.0 it runs only where the interface is that version, from 1.0
 * where the major version is the same and the minor one at least this
 * ([`crate::catalog::runs_here`]).
 */
interface: string, 
/**
 * Categories it adds to the marketplace: catalogs offer items of them
 * (`automations/automation`), and adding one hands it to the plugin
 * (an app's `catalog-item` call).
 */
catalog?: Array<CatalogCategory>, };


export type MapImportPerson = { user_id: UserId | null, 
/**
 * Match them automatically again (`user_id` is then ignored).
 */
auto?: boolean, };


export type MarkRead = { 
/**
 * Those to mark; none: all of them.
 */
keys?: Array<string>, };


export type MarketProposalClose = { 
/**
 * The person took it (installed or added it); else dismissed.
 */
taken: boolean, };


/**
 * What the catalogs offer.
 */
export type Marketplace = { catalogs: Array<CatalogInfo>, offers: Array<Offer>, };


/**
 * Something of the marketplace the assistant proposed, waiting for a person
 * to look at it there (the assistant never installs anything itself).
 */
export type MarketplaceProposal = { 
/**
 * The catalog's id.
 */
catalog: string, kind: EntryKind, id: string, name: string, 
/**
 * An item's category (`automations/automation`).
 */
category?: string, 
/**
 * Why, in the assistant's words.
 */
why: string, session_id: SessionId | null, created_at: number, };


/**
 * How a tracker's person was matched to a Stithy user.
 */
export type MatchedBy = "email" | "login" | "name" | "hand";


export type Member = { user: User, role: ProjectRole, };


export type MemberList = { members: Array<Member>, 
/**
 * The current user may add, change and remove members.
 */
can_manage: boolean, };


/**
 * A mode an agent can be in: Claude Code's permission modes, pi's plan mode.
 */
export type ModeSpec = { id: string, label: string, description: string, 
/**
 * A running session can switch to it; Shift+Tab cycles in this order.
 */
switchable: boolean, 
/**
 * What the harness does when no mode is chosen (pi's `default`), so
 * not offered beside "the default".
 */
default: boolean, };


/**
 * How a running session switches between modes.
 */
export type ModeSwitch = "none" | "shift_tab" | "extension";


/**
 * A model a harness can run, for the model picker.
 */
export type ModelInfo = { 
/**
 * Passed to the harness's `--model`.
 */
id: string, label: string, 
/**
 * Grouping in the picker, e.g. "Always the latest" or a provider.
 */
group: string, };


/**
 * Where a model runs, which decides the labels it may read.
 */
export type ModelLocation = "cloud" | "on_prem" | "local";


/**
 * Where the server's models run, from its config.
 */
export type ModelLocations = { locations: Array<ModelPlace>, };


/**
 * Where models whose id starts with `model` run (`[[model_locations]]` in
 * the daemon's config); a model no rule names runs in the cloud.
 */
export type ModelPlace = { model: string, location: ModelLocation, };


/**
 * A price set on the server for models whose id starts with `model`: it
 * replaces the built-in API price, or prices a model without one.
 */
export type ModelPrice = { 
/**
 * The start of the model id, e.g. `claude-sonnet-5` or `us.anthropic.`.
 */
model: string, 
/**
 * US dollars per million tokens.
 */
input: number, output: number, 
/**
 * Cache reads; a tenth of the input price when not set.
 */
cache_read?: number, };


/**
 * The task as it was at `at`.
 */
export type Moment = { at: number, 
/**
 * The worktree's files then; none for tasks from before snapshots.
 */
snapshot: TaskSnapshot | null, 
/**
 * The files the task had changed then, against its base then.
 */
files: Array<FileChange>, 
/**
 * Commits on the task's branch since.
 */
commits_since: number, 
/**
 * The files differ in a later snapshot, committed or not.
 */
changed_since: boolean, 
/**
 * Line comments written by then, with what became of them.
 */
comments: Array<MomentComment>, };


export type MomentComment = { comment: ReviewComment, 
/**
 * The first commit after the comment that changed its file, once its lines changed.
 */
fixed_in: Commit | null, };


/**
 * A move the target state's gates refused: the task stays.
 */
export type MoveRefusal = { 
/**
 * The state it stays in, and the one it didn't enter, by name.
 */
from: string, to: string, 
/**
 * The state it didn't enter, by id.
 */
to_state: string, 
/**
 * Every gate of that state, the ones that passed too.
 */
gates: Array<GateVerdict>, 
/**
 * Whoever asked may move it anyway (a project owner).
 */
can_force: boolean, };


/**
 * What Settings → Plugins shows a person: their own plugins, those shared
 * with them, and everyone's.
 */
export type MyPlugins = { own: Array<OwnPlugin>, shared: Array<OwnPlugin>, server: Array<ServerPlugin>, };


/**
 * Which moments a person hears about.
 */
export type NeedKinds = { agent_asks: boolean, persons_step: boolean, proposal: boolean, agent_quiet: boolean, task_ready: boolean, plugin_asks: boolean, plugin: boolean, connection: boolean, };


export type NewCollectionPlugin = { name: string, 
/**
 * What it does, in a sentence (its manifest's description).
 */
description?: string, };


/**
 * A new collection: for the person alone, or shared with everyone, a group
 * or a project's members.
 */
export type NewPluginCollection = { name: string, only_me: boolean, group?: UserGroupId, project?: ProjectId, };


/**
 * A person's notification settings (stored as a preference).
 */
export type NotificationPrefs = { 
/**
 * What push and email tell about.
 */
kinds: NeedKinds, 
/**
 * Send emails (to the account's address).
 */
email: boolean, 
/**
 * How long something waits before it's emailed; dealt with by then, it isn't.
 */
delay_min: number, 
/**
 * No email while a Stithy page is open in front of you.
 */
skip_when_present: boolean, 
/**
 * Projects heard about less than everything; the rest: everything.
 */
projects: { [key in ProjectId]: ProjectNotify }, 
/**
 * Notification channel plugins, by the plugin's id.
 */
channels: { [key in string]: ChannelPrefs }, };


export type NotificationSettings = { prefs: NotificationPrefs, 
/**
 * Where emails go.
 */
email: string | null, 
/**
 * The server can send emails (`[email]` in its config).
 */
email_configured: boolean, 
/**
 * Links in emails are complete (`public_url` is set).
 */
links_work: boolean, 
/**
 * The notification channel plugins that run on this server.
 */
channels: Array<ChannelView>, };


/**
 * An entry of a catalog as this server sees it: what is installed of it
 * and what newer version it offers.
 */
export type Offer = { 
/**
 * The catalog's id.
 */
catalog: string, entry: CatalogEntry, 
/**
 * The version installed here.
 */
installed?: string, 
/**
 * It was removed here with its data kept: installed again, it has it back.
 */
kept: boolean, 
/**
 * A newer version it can run.
 */
update?: Update, 
/**
 * A plugin collection's plugin that can be a person's own: anyone the
 * collection is for adds it for its people, then turns it on for
 * themselves.
 */
for_people: boolean, 
/**
 * Added for the collection's people (`installed` is its version).
 */
added: boolean, 
/**
 * Added, and the person looking has it on for themselves.
 */
on_for_me: boolean, };


export type OutputId = string;


/**
 * What an agent's output is, for how it shows.
 */
export type OutputKind = "log" | "image" | "file";


/**
 * A person's own plugin as one person sees it.
 */
export type OwnPlugin = { plugin: PluginInfo, 
/**
 * What they allowed it and where; none: it isn't on for them.
 */
used?: PluginUse, 
/**
 * How many people turned it on.
 */
users: number, 
/**
 * It asks for more than they allowed it (it was updated): until they
 * allow it again, it runs with what it had.
 */
asks_more: boolean, 
/**
 * Its own: where its author shared it; shared with them: the entry.
 */
share?: PluginShare, };


export type PageSiteId = string;


/**
 * A site to add: the tracker that reads it, its address, the account (none
 * for a personal access token) and the token.
 */
export type PageSiteInput = { tracker: string, url: string, username: string, token: string, };


/**
 * What signing in to a site said.
 */
export type PageSiteSaved = { said: string, };


/**
 * A site as the web UI sees it: never the token.
 */
export type PageSiteView = { id: PageSiteId, 
/**
 * The tracker whose plugin reads it (`jira`).
 */
tracker: string, url: string, username: string, created_at: number, };


/**
 * A project's pages sites, and the trackers that can read them.
 */
export type PageSites = { sites: Array<PageSiteView>, providers: Array<PagesProvider>, };


/**
 * What a tracker plugin says of the sites whose pages it reads, signed in
 * (`[tracker.pages]`: Confluence for Jira): a project adds such sites
 * under Project settings → Connections, and plugins read their pages
 * (`connections.page`).
 */
export type PagesInfo = { 
/**
 * What the sites are ("Confluence"): the section's title.
 */
label: string, 
/**
 * The site's address, as people open it.
 */
address: FormField, 
/**
 * Who signs in, when the site asks.
 */
username: FormField | null, token: FormField, };


/**
 * A tracker whose plugin runs and reads pages, with how its sites are added.
 */
export type PagesProvider = { tracker: string, pages: PagesInfo, };


/**
 * A code that pairs a runner, and the command that uses it.
 */
export type PairingCode = { code: string, expires_at: number, };


/**
 * A place a part is used, with a link to it in the web UI.
 */
export type PartUse = { label: string, link?: string, };


/**
 * A person's own plugin as the managers see it: never what it shows.
 */
export type PeoplesPlugin = { plugin: PluginInfo, 
/**
 * How many people turned it on.
 */
users: number, };


export type PermissionOption = { optionId: string, name: string, kind: PermissionOptionKind, };


export type PermissionOptionKind = "allow_once" | "allow_always" | "reject_once" | "reject_always" | "other";


/**
 * A permission request the agent waits on, as the web UI shows it.
 */
export type PermissionPrompt = { 
/**
 * What the agent wants to do: "Write ACP-NOTES.md".
 */
title: string, options: Array<PermissionOption>, 
/**
 * What it asks the person instead, with its own question tool
 * (`acp::QUESTIONS`): answered with `answer_questions`, not an option.
 */
questions: Array<Question>, };


/**
 * What a plugin asks to be allowed, besides its log.
 */
export type Permissions = { 
/**
 * Keys and values of its own, up to this many KiB.
 */
storage_kib: number, 
/**
 * Hosts it may send HTTP requests to: `api.github.com`, `*.atlassian.net`;
 * a tracker also [`CONNECTION_HOST`].
 */
http: Array<string>, 
/**
 * Those hosts may be in private networks (an on-premises server).
 */
private_network: boolean, 
/**
 * A harness: places in its agents' accounts it reads and writes, and
 * its agents may change in a sandbox: `~/.claude`, `$CLAUDE_CONFIG_DIR`.
 */
files: Array<string>, 
/**
 * A harness: programs it runs in its agents' accounts, by name (`claude`).
 */
programs: Array<string>, 
/**
 * Its views: the parts of Stithy's API they may use, as the viewer.
 */
api: Array<ApiScope>, 
/**
 * Its tables and SQL in the server's database, up to this many KiB.
 */
database_kib: number, 
/**
 * What it is told of (`task.created`, …, see [`PLUGIN_EVENTS`]).
 */
events: Array<string>, 
/**
 * Addresses others may send it requests to
 * (`/api/plugins/<id>/hooks/<name>`), by name; it checks who sent them.
 */
webhooks: Array<string>, 
/**
 * It adds to what agents start with (their first prompt).
 */
agent_context: boolean, 
/**
 * What it may ask people to let it do as them in the background (with
 * no one looking): the parts of the API, each person choosing.
 */
act_as: Array<ApiScope>, 
/**
 * It reads issues and pages through the projects' connections (their
 * trackers and pages sites), with their accounts.
 */
connections: boolean, 
/**
 * It lists and calls the tools of the projects' MCP servers, in the
 * project's sandbox, as the account of the person it names.
 */
mcp: boolean, 
/**
 * It reads the projects' repositories: files on a branch or in a
 * task's working copy, and what a task changed.
 */
repository: boolean, 
/**
 * It runs steps of the catalog (create a task, start an agent, run a
 * command…) in the projects, as people who let it act as them; each
 * kind also needs its part of the API.
 */
steps: boolean, 
/**
 * It tells people that something needs them, among their needs and as
 * they chose to hear of them.
 */
needs: boolean, 
/**
 * It pauses agents (a project's, a task's, a person's) until it lets
 * them go on: running ones stop, new ones don't start.
 */
holds: boolean, 
/**
 * It sends e-mail, the way the server sends its own (its `[email]`).
 */
mail: boolean, };


/**
 * Someone a project's tasks can be assigned to.
 */
export type Person = { id: UserId, username: string, display_name: string | null, };


export type PlaceUsage = { 
/**
 * The state, or `state:stage`.
 */
place: string, name: string, usage: TokenUsage, };


/**
 * What the person may do with plugins.
 */
export type PluginAccess = { 
/**
 * Install plugins for everyone, allow what they ask, choose where they're used.
 */
manage: boolean, };


/**
 * What plugins did in the last days.
 */
export type PluginAudit = { lines: Array<AuditRow>, reads: Array<AuditReadRow>, keep_days: number, };


/**
 * The most plugins may be allowed.
 */
export type PluginCap = { reach: Reach, 
/**
 * With `Listed`: the hosts (`*.example.com` for its subdomains).
 */
hosts: Array<string>, private_network: boolean, 
/**
 * The most data each may keep, in MiB; none: what it asks.
 */
storage_mib?: number, 
/**
 * Change tasks (`tasks.write`).
 */
change_tasks: boolean, 
/**
 * Start, prompt and stop agents (`agents.start`, `agents.drive`).
 */
agents: boolean, 
/**
 * Change worktrees and code (`code.write`).
 */
code: boolean, };


/**
 * What a plugin is for: the one category the marketplace lists it under.
 */
export type PluginCategory = "agents" | "trackers" | "automation" | "board" | "knowledge" | "insight" | "notifications" | "other";


export type PluginCollectionId = string;


/**
 * Who uses an everyone's plugin's views and tools.
 */
export type PluginGroups = { 
/**
 * These groups' members; left out: everyone.
 */
groups?: Array<UserGroupId>, };


/**
 * An installed plugin, as the marketplace shows it.
 */
export type PluginInfo = { manifest: Manifest, 
/**
 * What it may do: at most what its manifest asks.
 */
granted: Permissions, state: PluginState, 
/**
 * Why it was stopped, or what didn't load.
 */
problem?: string, 
/**
 * The catalog it was installed from (`stithy`, the official one);
 * none: uploaded. Its catalog's newer versions update it.
 */
catalog?: string, 
/**
 * The version it had before its last update, kept to go back to.
 */
previous?: string, 
/**
 * A newer version people said "not now" to.
 */
skipped?: string, 
/**
 * Used only in the projects it is turned on for; none: in all.
 */
projects?: Array<ProjectId>, 
/**
 * The harness it is, while it runs (a harness plugin).
 */
harness?: HarnessId, 
/**
 * The SHA-256 of its WebAssembly.
 */
sha256: string, 
/**
 * A person's own plugin: theirs. None: for everyone.
 */
owner?: UserId, 
/**
 * Everyone's plugin whose views and tools only these groups' members
 * use (none: nobody); left out: everyone.
 */
groups?: Array<UserGroupId>, installed_at: number, updated_at: number, };


/**
 * One line of a plugin's log.
 */
export type PluginLogLine = { at: number, 
/**
 * `debug`, `info`, `warn`, `error`; `failure` for a call that crashed,
 * timed out or ran out of memory.
 */
level: string, message: string, };


/**
 * Besides the admins, who may install plugins for everyone.
 */
export type PluginManagers = { users: Array<UserId>, groups: Array<UserGroupId>, };


/**
 * Who to name, and who no longer: applied to the managers as they are, so
 * two admins changing them at once both have their way.
 */
export type PluginManagersChange = { add?: PluginManagers, remove?: PluginManagers, };


/**
 * The organisation's rules for plugins.
 */
export type PluginPolicy = { 
/**
 * Only plugins signed by one of `keys` (those that came with Stithy too are trusted).
 */
signed_only: boolean, keys: Array<SigningKey>, 
/**
 * Only these plugins (by id), whoever signed them; none: any.
 */
only?: Array<string>, 
/**
 * People may add plugins for themselves.
 */
own_plugins: boolean, 
/**
 * Plugins for everyone may bring harnesses, trackers, channels, steps and gates.
 */
kinds: boolean, everyone: PluginCap, own: PluginCap, 
/**
 * Projects where only plugins for everyone run, never people's own.
 */
restricted: Array<ProjectId>, 
/**
 * The organisation's catalogs, beside Stithy's.
 */
catalogs: Array<CompanyCatalog>, 
/**
 * No update is installed by itself: an admin approves each.
 */
approve_updates: boolean, 
/**
 * Plugins kept at their version (by id): updated only by hand.
 */
pinned: Array<string>, };


/**
 * A release done.
 */
export type PluginReleased = { version: string, tag: string, 
/**
 * Pushed to the collection's remote (none: it has none).
 */
pushed: boolean, 
/**
 * The plugin installed on this server was updated to it.
 */
installed: boolean, };


/**
 * A plugin's development sessions, everyone's, newest first; with the
 * project they belong to (the collection's).
 */
export type PluginSessions = { project_id: ProjectId, sessions: Array<AgentSession>, };


/**
 * Where a plugin is shared: its entry in the team library.
 */
export type PluginShare = { entry: TeamEntry, 
/**
 * The version shared, and what changed in it.
 */
version: string, note: string, };


/**
 * Whether a plugin runs.
 */
export type PluginState = "needs_grant" | "running" | "disabled" | "stopped" | "removed";


/**
 * A person who turned a person's own plugin on: what they allowed it and
 * where.
 */
export type PluginUse = { user: UserId, 
/**
 * At most what its manifest asks.
 */
granted: Permissions, 
/**
 * What it asked when they last allowed it.
 */
asked: Permissions, 
/**
 * Used only in these of their projects; none: in all.
 */
projects?: Array<ProjectId>, turned_on_at: number, };


/**
 * One view of a running plugin, with what it was allowed
 * (`GET /api/plugin-views`).
 */
export type PluginView = { plugin: string, 
/**
 * The plugin's name.
 */
plugin_name: string, version: string, author?: string, view: ViewSpec, 
/**
 * The plugin comes with Stithy (from its official catalog): its views
 * show as Stithy's own, without a plugin's by-line.
 */
official: boolean, 
/**
 * The parts of the API it was allowed, as the viewer.
 */
api: Array<ApiScope>, 
/**
 * The viewer's working copy of the plugin, which they develop,
 * in place of the installed version.
 */
dev?: DevVersion, };


/**
 * The policy saved, and the plugins it turned off.
 */
export type PolicySaved = { policy: PluginPolicy, 
/**
 * The names of the plugins turned off because the policy doesn't allow them.
 */
turned_off: Array<string>, };


/**
 * A comment on one of a task's pull requests, as Stithy keeps it.
 */
export type PrComment = { id: PrCommentId, task_id: TaskId, 
/**
 * The pull request's link id, e.g. `acme/app#12`.
 */
pull_request: string, external_id: string, thread: string | null, in_reply_to: string | null, author: string, body: string, path: string | null, line: number | null, url: string | null, verdict: ReviewVerdict | null, resolved: boolean, 
/**
 * Stithy posted it (a reply): it never asks for anything.
 */
ours: boolean, 
/**
 * When it was written, on the forge.
 */
created_at: number, 
/**
 * When Stithy first saw it.
 */
seen_at: number, 
/**
 * The triage agent's reading of it.
 */
assessment: string | null, recommendation: CommentAction | null, 
/**
 * What the user decided.
 */
action: CommentAction | null, 
/**
 * The reply to post (drafted by the agent, edited by the user); for a
 * change, posted after the push that makes it.
 */
reply: string | null, 
/**
 * Handed to the builder.
 */
sent_at: number | null, replied_at: number | null, 
/**
 * Dealt with: replied to, or skipped.
 */
done_at: number | null, 
/**
 * Handed to a "Pull request activity" trigger as new.
 */
notified_at: number | null, };


export type PrCommentId = string;


/**
 * What happened on a task's pull request, for the "Pull request activity" trigger.
 */
export type PrEvent = "comments" | "approved" | "merged" | "closed" | "commits" | "checks_failed" | "checks_passed";


/**
 * Who presses a button. A person sees a button only when it is theirs to
 * press: an agents' button (the AI reviewer's Approve) isn't on the task page.
 */
export type PressedBy = "people" | "agents" | "both";


/**
 * The prices that apply.
 */
export type Prices = { 
/**
 * Set in the daemon's config (`[[prices]]`); they win over the built-in ones.
 */
prices: Array<ModelPrice>, 
/**
 * Anthropic's API prices Stithy knows.
 */
builtin: Array<ModelPrice>, };


/**
 * A named set of launch options layered over the harness's own config when
 * a session starts: model, permission mode, thinking level, extra Claude
 * settings and a few allowlisted CLI flags.
 */
export type Profile = { id: ProfileId, owner_id: UserId, created_at: number, updated_at: number, name: string, harness: HarnessId, model: string | null, 
/**
 * Claude's `--permission-mode`.
 */
permission_mode: string | null, 
/**
 * Claude's `--effort`, pi's `--thinking`.
 */
thinking: string | null, 
/**
 * Claude settings merged into the `--settings` JSON (Claude only).
 */
settings: Record<string, unknown>, 
/**
 * Extra command-line arguments; only the harness's flags ([`HarnessDescriptor::flags`]).
 */
args: Array<string>, 
/**
 * Run in a terminal rather than as a chat, where the harness has both.
 */
terminal: boolean, };


export type ProfileId = string;


/**
 * The user-editable part of a [`Profile`].
 */
export type ProfileSpec = { name: string, harness: HarnessId, model: string | null, 
/**
 * Claude's `--permission-mode`.
 */
permission_mode: string | null, 
/**
 * Claude's `--effort`, pi's `--thinking`.
 */
thinking: string | null, 
/**
 * Claude settings merged into the `--settings` JSON (Claude only).
 */
settings: Record<string, unknown>, 
/**
 * Extra command-line arguments; only the harness's flags ([`HarnessDescriptor::flags`]).
 */
args: Array<string>, 
/**
 * Run in a terminal rather than as a chat, where the harness has both.
 */
terminal: boolean, };


/**
 * A git repository the user added.
 */
export type Project = { id: ProjectId, owner_id: UserId, name: string, 
/**
 * The project folder: the main working tree of a normal repository, or the
 * folder holding a bare repository and its worktrees.
 */
path: string, 
/**
 * The shared git directory (`<path>/.git`, or e.g. `<path>/.bare`).
 */
git_dir: string, 
/**
 * Bare layout: no main working tree, all checkouts are linked worktrees.
 */
bare: boolean, default_branch: string, created_at: number, };


/**
 * A project's escalation, and whether the user may change it.
 */
export type ProjectEscalation = { settings: EscalationSettings, can_manage: boolean, };


/**
 * A task event with where it happened, for activity across projects.
 */
export type ProjectEvent = { project_id: ProjectId, task_number: number, task_title: string, id: TaskEventId, task_id: TaskId, kind: TaskEventKind, message: string, actor: string, session_id: SessionId | null, created_at: number, };


export type ProjectId = string;


/**
 * What a person hears about one project.
 */
export type ProjectNotify = "everything" | "mine" | "nothing";


export type ProjectOverview = { projects: Array<ProjectStats>, 
/**
 * The newest task activity across the projects, newest first: more than the
 * page shows, which leaves out the steps that say little.
 */
activity: Array<ProjectEvent>, };


/**
 * A user's role in a project. Owners (and admins) also manage members and can
 * remove the project; everything else is open to every member.
 */
export type ProjectRole = "owner" | "member";


/**
 * A project's sandbox settings, over the server's.
 */
export type ProjectSandbox = { enabled: boolean, 
/**
 * More paths in the home directory agents may read, e.g. `.ssh` for pushing.
 */
home_read: Array<string>, 
/**
 * More paths in the home directory agents may change, e.g. `.cache`.
 */
home_write: Array<string>, };


export type ProjectStats = { project_id: ProjectId, 
/**
 * The tasks of all its workflows by where they are: Backlog (a workflow's first column),
 * In progress, Done (its last), as the board shows them across workflows.
 */
states: Array<StateCount>, tasks: number, worktrees: number, };


/**
 * A project as listed for one user.
 */
export type ProjectView = { 
/**
 * None for admins who are not members.
 */
role: ProjectRole | null, 
/**
 * May manage members and remove the project.
 */
can_manage: boolean, 
/**
 * The tutorial's example project.
 */
tutorial: boolean, id: ProjectId, owner_id: UserId, name: string, 
/**
 * The project folder: the main working tree of a normal repository, or the
 * folder holding a bare repository and its worktrees.
 */
path: string, 
/**
 * The shared git directory (`<path>/.git`, or e.g. `<path>/.bare`).
 */
git_dir: string, 
/**
 * Bare layout: no main working tree, all checkouts are linked worktrees.
 */
bare: boolean, default_branch: string, created_at: number, };


/**
 * One of a project's workflows, each with its own board.
 */
export type ProjectWorkflow = { id: WorkflowId, 
/**
 * Tasks made without choosing go here; it can't be deleted.
 */
is_default: boolean, workflow: Workflow, };


export type ProposalReply = { text: string, };


export type ProposeWorkflow = { 
/**
 * The workflow it changes; none: the default (ignored with `new`).
 */
workflow_id: WorkflowId | null, 
/**
 * A workflow to add instead.
 */
new: boolean, workflow: Workflow, summary: string, changes: Array<ProposedChange>, 
/**
 * The plugin's agent that proposes it: replies go to it.
 */
session_id: SessionId | null, };


/**
 * One change of a proposal, with what led to it.
 */
export type ProposedChange = { what: string, why: string, 
/**
 * Task numbers behind it.
 */
tasks: Array<number>, };


export type PullRequestCheck = { events: Array<PrEvent>, };


/**
 * One question: a line, optionally a short header and a description, and up
 * to four options (one maybe recommended); the user can always answer in
 * their own words instead.
 */
export type Question = { question: string, 
/**
 * A short label for it, e.g. "Auth method".
 */
header: string | null, description: string | null, options: Array<QuestionOption>, 
/**
 * Index of the option the agent recommends.
 */
recommended: number | null, 
/**
 * The user may pick several options.
 */
multi_select: boolean, };


export type QuestionOption = { label: string, description: string | null, };


/**
 * Which other sites plugins may be allowed to reach.
 */
export type Reach = "any" | "listed" | "no";


/**
 * Another task, as a task's page names it.
 */
export type RelatedTask = { id: TaskId, number: number, title: string, 
/**
 * The name of the column it is in.
 */
column: string, 
/**
 * It is in its workflow's last column.
 */
done: boolean, };


/**
 * How a session relates to its parent in the session tree.
 */
export type Relation = "root" | "fork" | "spawned";


export type ReleasePlugin = { version: string, 
/**
 * What changed, for those who update.
 */
notes?: string, };


/**
 * What removing a plugin does: each part it adds, where it is used, and
 * what becomes of it.
 */
export type RemovalReport = { parts: Array<RemovedPart>, 
/**
 * Why it can't be removed now (a harness's sessions still run).
 */
blocked?: string, 
/**
 * It keeps data (what it stored, its tables): kept unless asked to delete it.
 */
keeps_data: boolean, };


/**
 * A label to take off every task of the project.
 */
export type RemoveLabel = { label: string, };


export type RemoveQuery = { 
/**
 * What it kept goes too; else it has it back when installed again.
 */
delete_data: boolean, };


/**
 * Columns to take out of a workflow, with their wiring (not saved).
 */
export type RemoveStates = { workflow: Workflow, states: Array<string>, };


export type RemovedPart = { 
/**
 * "Node type “Post to Slack”", "Page “Backlog”".
 */
name: string, effect: Effect, 
/**
 * What it does to the uses: "Their steps stop working".
 */
says: string, uses: Array<PartUse>, };


/**
 * What an agent that worked on a review comment did with it.
 */
export type ReplyKind = "fixed" | "wont_fix" | "question";


/**
 * Another plugin's request a plugin sends.
 */
export type RequestUse = { plugin: string, request: string, };


/**
 * A review comment on a line of a worktree's diff. Drafts until sent to an agent.
 */
export type ReviewComment = { id: ReviewCommentId, project_id: ProjectId, worktree_id: WorktreeId, path: string, side: DiffSide, line: number, 
/**
 * The last line when the comment covers a range (`line..=end_line`).
 */
end_line: number | null, 
/**
 * The commented lines' text when the comment was written.
 */
line_text: string, body: string, author_id: UserId, created_at: number, sent_at: number | null, sent_to: SessionId | null, 
/**
 * The worktree's commit when the comment was written.
 */
commit: string | null, 
/**
 * Since when the commented lines are no longer in the file: the code
 * changed (for a sent comment, probably because it was addressed).
 */
code_changed_at: number | null, 
/**
 * The agent that wrote it (a reviewer); otherwise the user did.
 */
author_session_id: SessionId | null, 
/**
 * The review round it belongs to.
 */
round_id: RoundId | null, 
/**
 * When the thread was resolved; None while it is open.
 */
resolved_at: number | null, 
/**
 * Who resolved it: a person, or the reviewer agent that wrote it.
 */
resolved_by_user: UserId | null, resolved_by_session: SessionId | null, 
/**
 * The thread: replies by people and agents, oldest first.
 */
replies: Array<ReviewReply>, };


export type ReviewCommentId = string;


/**
 * A reply on a review comment.
 */
export type ReviewReply = { id: ReviewReplyId, comment_id: ReviewCommentId, body: string, 
/**
 * Set by an agent that worked on the comment.
 */
kind: ReplyKind | null, author_id: UserId, 
/**
 * The agent that wrote it; otherwise the person did.
 */
author_session_id: SessionId | null, created_at: number, };


export type ReviewReplyId = string;


/**
 * What a worktree's changes are compared against.
 */
export type ReviewScope = "branch" | "uncommitted";


/**
 * A reviewer's verdict on the whole pull request.
 */
export type ReviewVerdict = "approved" | "changes_requested";


export type RoundId = string;


/**
 * A round with its line comments, as the task page shows it.
 */
export type RoundView = { comments: Array<ReviewComment>, id: RoundId, task_id: TaskId, 
/**
 * Which loop it belongs to (a workflow can have several), e.g. `review`.
 */
loop: string, 
/**
 * Rounds count up within a series; a series ends with an approval or a
 * handover at the limit, and the next round starts a new one.
 */
series: number, number: number, verdict: Verdict, 
/**
 * The reviewer's written review (Markdown).
 */
review: string, reviewer_session_id: SessionId | null, builder_session_id: SessionId | null, 
/**
 * The `summary` document's version the builder had written by then.
 */
summary_version: number | null, 
/**
 * The workflow's round limit when it was recorded.
 */
limit: number | null, 
/**
 * The limit was reached: the task went to a person instead of back to the builder.
 */
handed_over: boolean, 
/**
 * When the reviewer started.
 */
started_at: number, ended_at: number, };


/**
 * What of an imported item a rule looks at.
 */
export type RuleField = "issue_type" | "label";


export type RunnerId = string;


/**
 * A runner as people see it.
 */
export type RunnerInfo = { id: RunnerId, user_id: UserId, name: string, is_default: boolean, online: boolean, 
/**
 * Since when it is connected (unix seconds), while it is.
 */
online_since: number | null, last_seen_at: number | null, 
/**
 * What it says about its machine, while connected.
 */
host: string | null, os_user: string | null, version: string | null, created_at: number, };


export type Sandbox = { 
/**
 * Agents are sandboxed unless a project or agent turns it off.
 */
enabled: boolean, 
/**
 * Agents that can't be sandboxed don't start.
 */
required: boolean, };


export type SaveNotifications = { prefs: NotificationPrefs, email: string | null, };


/**
 * A schedule checked: in words with its next times, or what's wrong with it.
 */
export type SchedulePreview = { 
/**
 * Why it isn't a schedule, if it isn't.
 */
error: string | null, 
/**
 * In words, e.g. "Weekdays at 09:00".
 */
describe: string | null, 
/**
 * Its next times in the server's time zone, as RFC 3339 with the offset.
 */
next: Array<string>, 
/**
 * The server's time zone, e.g. `Europe/Berlin`.
 */
zone: string, };


/**
 * One of everyone's plugins, as a member sees it under "On this server".
 */
export type ServerPlugin = { id: string, name: string, description: string, 
/**
 * What it brings: `harness`, `tracker`, `channel`, `steps`, `tools`, `views`.
 */
brings: Array<string>, };


export type SessionDetail = { attach_command: string, 
/**
 * Whether the current user may type into it.
 */
can_type: boolean, 
/**
 * Context use and plan limits, as the harness last reported them.
 */
usage: AgentUsage | null, 
/**
 * A hold (a budget's) stopped it, and still holds it: why. It goes on
 * by itself once nothing holds it.
 */
held: string | null, 
/**
 * The person's runner it runs on; none: one that was removed, or from before runners.
 */
machine: Machine | null, id: SessionId, project_id: ProjectId, worktree_id: WorktreeId, 
/**
 * The task the session works on, if any.
 */
task_id: TaskId | null, harness: HarnessId, 
/**
 * The model it was started with, then the one its transcript last named.
 * `None` until known (the harness's default).
 */
model: string | null, 
/**
 * The profile it was started with.
 */
profile_id: ProfileId | null, 
/**
 * The app user it runs for: who started it, or whose agent spawned it.
 */
user_id: UserId | null, 
/**
 * The runner it runs on (its id); always set for new sessions (`None`: from before Stithy ran agents only on runners).
 */
run_as: string | null, 
/**
 * The harness's own conversation id, once known.
 */
harness_session_id: string | null, parent_id: SessionId | null, relation: Relation, title: string, state: SessionState, 
/**
 * Short human-friendly number within the project (`#3`).
 */
number: number, 
/**
 * tmux session name while running.
 */
terminal: string, 
/**
 * What the agent is doing right now, e.g. "Bash: cargo test".
 */
activity: string | null, 
/**
 * Claude Code's permission mode (`manual`, `acceptEdits`, `plan`, `auto`, ...)
 * as last seen; None until known or for harnesses without modes.
 */
permission_mode: string | null, 
/**
 * While a turn runs: when the agent last showed a sign of progress (a
 * hook, a transcript write), set once it has shown none for a while. It
 * may be stuck, or running something long and quiet.
 */
quiet_since: number | null, 
/**
 * While a usage limit stops it: when Stithy sends it on (unix seconds),
 * the limit's reset or a retry.
 */
resume_at: number | null, 
/**
 * The library agent it runs as (see [`crate::library`]).
 */
agent: string | null, 
/**
 * Its part in the task's workflow, e.g. `builder` or `reviewer`.
 */
role: string | null, 
/**
 * The plugin it develops (its id), in the collection that is its
 * project (role [`crate::collection::PLUGIN_DEV_ROLE`]).
 */
plugin_id: string | null, 
/**
 * It runs in a sandbox (see [`crate::sandbox`]): only its worktree is writable.
 */
sandboxed: boolean, 
/**
 * A chat over ACP rather than a terminal.
 */
chat: boolean, 
/**
 * Why not, when it was started without one (none for sessions started
 * before Stithy had a sandbox).
 */
unsandboxed: Unsandboxed | null, 
/**
 * Who started it when not a person, as a timeline actor
 * (`<plugin>:<label>`, e.g. `automations:Nightly`); `None`:
 * [`Self::user_id`] did.
 */
started_by: string | null, 
/**
 * How its agent ended, when Stithy saw it end (see [`exit_wrapper`]).
 */
exit: SessionExit | null, 
/**
 * The tokens it used and their cost, as its transcript last showed.
 */
spent: TokenUsage | null, created_at: number, updated_at: number, };


/**
 * How an agent's process ended: its exit code and the last lines it printed.
 */
export type SessionExit = { code: number, output: string, };


export type SessionId = string;


export type SessionInfo = { user: User, csrf_token: string, 
/**
 * The runner the user's agents run on (its name); `None`: they have none, so their agents can't start.
 */
runs_as: string | null, };


export type SessionList = { sessions: Array<AgentSession>, subruns: Array<Subrun>, };


export type SessionState = "starting" | "working" | "waiting" | "idle" | "exited";


export type SessionUsage = { session_id: SessionId, usage: TokenUsage, };


/**
 * A block of a workflow (by its place in `origins`) to give a skip button
 * with this text, or none (not saved).
 */
export type SetSkip = { workflow: Workflow, origin: number, skip?: string, };


export type SettleUpstream = { field: SyncedField, 
/**
 * Take the tracker's value; false keeps the task's.
 */
take: boolean, };


/**
 * Whom to share a plugin with, and what changed since it was shared last.
 */
export type ShareSave = { 
/**
 * Everyone when left out.
 */
scope?: TeamScope, note: string, };


/**
 * A key whose signatures the organisation trusts.
 */
export type SigningKey = { name: string, 
/**
 * The public key: base64 of its 32 bytes, as `stithyd plugin key` prints it.
 */
key: string, 
/**
 * "4F2A…91C0", filled in when shown.
 */
fingerprint: string, };


export type SkipRequest = { version: string, };


export type SnapshotId = string;


/**
 * Why a snapshot was taken.
 */
export type SnapshotReason = "turn_end" | "moved";


export type SourceFailing = { source: ImportSourceId, 
/**
 * The syncs that failed in a row.
 */
failures: number, 
/**
 * When the first of them was.
 */
since: number, };


export type StartAssistant = { 
/**
 * The first message; none to start without one.
 */
text: string | null, attachments: Array<UploadId>, };


export type StartPluginSession = { harness: HarnessId, prompt?: string, model?: string, };


export type StateCount = { id: string, name: string, count: number, };


export type Step = { "type": "button", 
/**
 * Ask the user for text (available to templates as `{{input}}`).
 */
input?: InputSpec | null, 
/**
 * Who presses it: people on the task page, agents through their
 * Stithy tools, or both.
 */
by: PressedBy, } | { "type": "entered", 
/**
 * Only when the task came from one of these states, or stages of a
 * state (`state:stage`).
 */
from?: Array<string>, } | { "type": "agent_finished", 
/**
 * Only an agent with this role (see `StartSession::role`).
 */
role?: string | null, } | { "type": "agent_failed", 
/**
 * Only an agent with this role (see `StartSession::role`).
 */
role?: string | null, } | { "type": "agent_waiting", role?: string | null, } | { "type": "session_exited", role?: string | null, } | { "type": "spawned_done" } | { "type": "issue_closed" } | { "type": "issue_commented" } | { "type": "pull_request", on: Array<PrEvent>, } | { "type": "branch", on: Array<BranchEvent>, } | { "type": "waited", minutes: number, } | { "type": "ensure_worktree", 
/**
 * Template for the worktree/branch name; default `task-{{task.number}}-{{task.slug}}`.
 */
name?: string | null, base?: string | null, } | { "type": "start_session", harness: HarnessId, 
/**
 * Template of the first prompt.
 */
prompt: string, model?: string | null, 
/**
 * Name of the project owner's profile to start it with.
 */
profile?: string | null, 
/**
 * The mode to start in, over the profile's (Claude Code's permission
 * modes; pi's default or plan).
 */
mode?: string | null, 
/**
 * A library agent to start: its instructions, skills, MCP servers and
 * access, and its harness, model, profile and mode where the step
 * leaves them open.
 */
agent?: string | null, 
/**
 * Its part in the task, e.g. `builder` or `reviewer`: later steps and
 * triggers can pick it by role.
 */
role?: string | null, 
/**
 * Template of a prompt for the task's running session with the role,
 * if there is one: it gets this instead of a new session starting.
 */
follow_up?: string | null, 
/**
 * What follows goes on once the agent's turn ends (Then), or it
 * fails or exits (If it fails), not as soon as it has started.
 */
wait?: boolean | null, 
/**
 * Plugin tools its agent doesn't get, beside those its library agent
 * leaves out: a tool's name or a plugin's id.
 */
leave_out?: Array<string>, } | { "type": "send_prompt", prompt: string, role?: string | null, 
/**
 * Send to the same session at most this often, e.g. one reminder.
 */
at_most?: number | null, } | { "type": "set_mode", mode: string, role?: string | null, } | { "type": "capture_document", name: string, role?: string | null, } | { "type": "stop_sessions", role?: string | null, } | { "type": "record_round", loop: string, verdict: Verdict, limit?: number | null, then?: string | null, 
/**
 * The stage of `then` to hand over to; default its first.
 */
then_stage?: string | null, } | { "type": "commit", message?: string | null, } | { "type": "push", 
/**
 * Default `origin`.
 */
remote?: string | null, } | { "type": "open_pull_request", 
/**
 * Templates; the title defaults to the task's, the body to its summary.
 */
title?: string | null, body?: string | null, 
/**
 * The branch to merge into; default the repository's default branch.
 */
base?: string | null, draft: boolean, command?: string | null, } | { "type": "run_command", command: string, 
/**
 * Default [`DEFAULT_COMMAND_MINUTES`].
 */
timeout_minutes?: number | null, } | { "type": "set_ticket_status", status: string, } | { "type": "post_replies" } | { "type": "set_stage", stage: string, } | { "type": "move_to", to: string, stage?: string, } | { "type": "checks_passed", 
/**
 * What the refusal says; else the gate's own words.
 */
message?: string, 
/**
 * When it can't tell (no forge, unreachable, too slow): let the
 * task through instead of refusing.
 */
let_through: boolean, } | { "type": "require", value: string, test: FlowTest, pattern: string, not: boolean, message?: string, } | { "type": "decide", 
/**
 * Template: what to judge.
 */
prompt: string, choices: Array<DecisionChoice>, harness: HarnessId, model?: string | null, profile?: string | null, 
/**
 * A library agent to judge with.
 */
agent?: string | null, } | { "type": "decide_by_script", command: string, choices: Array<DecisionChoice>, 
/**
 * Default [`DEFAULT_COMMAND_MINUTES`].
 */
timeout_minutes?: number | null, } | { "type": "if", value: string, test: FlowTest, pattern: string, } | { "type": "schedule", cron: string, } | { "type": "issue", on: Array<IssueEvent>, 
/**
 * Only issues of this import source; none: any.
 */
source?: ImportSourceId, 
/**
 * Only issues with one of these labels (`*` matches any text, as in `area/*`); none: any.
 */
labels: Array<string>, 
/**
 * Not issues with any of these labels.
 */
not_labels: Array<string>, 
/**
 * Only issues whose title or description matches this regular expression (in any case).
 */
matches?: string, 
/**
 * Only issues assigned so; none: anyone's.
 */
assignee?: AutomationIssueAssignee, } | { "type": "manual", 
/**
 * What it asks for, e.g. "The bug report"; none: it asks nothing.
 */
ask?: string, } | { "type": "checks", 
/**
 * The branch; empty: the project's default branch.
 */
branch: string, on: Array<AutomationChecksEvent>, } | { "type": "finished", 
/**
 * None only while paused (e.g. added from the team library): it has to be picked to resume.
 */
automation?: string, on: Array<AutomationRunEnd>, } | { "type": "tag", pattern: string, remote?: string, } | { "type": "webhook" } | { "type": "branch_pushed", branch: string, remote?: string, } | { "type": "create_task", title: string, description: string, labels: Array<string>, workflow?: WorkflowId | null, state?: string | null, } | { "type": "ask_assistant", prompt: string, };


/**
 * The task's story, oldest first.
 */
export type Story = { entries: Array<StoryEntry>, 
/**
 * When the user last looked at the task before now, if ever.
 */
last_seen: number | null, };


export type StoryEntry = { 
/**
 * Unique within the story, stable across reloads.
 */
id: string, at: number, kind: StoryKind, 
/**
 * "user:<name>", "agent:#<n>", "workflow", ...
 */
actor: string, title: string, detail: string | null, 
/**
 * The state the task was in then (a workflow state id), if known.
 */
state: string | null, 
/**
 * The state's stage then, if it has stages.
 */
stage: string | null, 
/**
 * Done by a person: a decision of theirs.
 */
decision: boolean, refs: StoryRefs, };


export type StoryKind = "created" | "moved" | "workflow" | "failed" | "note" | "edited" | "question" | "document" | "round" | "comments" | "commit" | "session_started" | "output" | "tracker_comment" | "command" | "gate";


/**
 * What an entry is about, to open it.
 */
export type StoryRefs = { document: string | null, version: number | null, round: RoundId | null, verdict: Verdict | null, session: SessionId | null, commit: string | null, comments: Array<ReviewCommentId>, output: OutputId | null, output_kind: OutputKind | null, 
/**
 * Tracker comments: where it is, the user its author is here, and
 * whether it was edited since.
 */
url: string | null, user: UserId | null, edited: boolean, 
/**
 * A command's state.
 */
command: CommandRunState | null, };


/**
 * A sub-agent running inside a session's process (e.g. Claude's Task tool).
 * Observed from hooks and transcripts; not separately controllable.
 */
export type Subrun = { id: SubrunId, session_id: SessionId, 
/**
 * The harness's id for the sub-agent.
 */
agent_id: string, agent_type: string | null, description: string | null, state: SessionState, started_at: number, ended_at: number | null, };


export type SubrunId = string;


/**
 * A field of an imported task that follows its tracker while unedited here.
 */
export type SyncedField = "title" | "description" | "assignee";


export type SystemInfo = { version: string, 
/**
 * The plugin interface this Stithy offers (`0.1`): before 1.0, plugins
 * made for this very minor version run here.
 */
plugin_interface: string, 
/**
 * More than one person signs in here: what is about other people
 * (assigning, who started an agent) shows only then.
 */
multi_user: boolean, sandbox: Sandbox, 
/**
 * Every tracker there is a plugin for: what links to them are called.
 */
trackers: Array<TrackerInfo>, };


/**
 * A table a plugin keeps: every row has a text `id` besides its columns.
 */
export type TableSpec = { 
/**
 * Lowercase letters, digits and `_`, starting with a letter.
 */
name: string, columns: { [key in string]: ColumnType }, 
/**
 * Columns looked up together, each list an index.
 */
indexes: Array<Array<string>>, 
/**
 * Columns no two rows share, each list together.
 */
unique: Array<Array<string>>, 
/**
 * Text columns searched by words (`search`).
 */
search: Array<string>, };


/**
 * The unit of work everything revolves around: sessions, documents (like the
 * plan) and the activity log hang off a task, and the project's workflow
 * moves it between states.
 */
export type Task = { id: TaskId, project_id: ProjectId, 
/**
 * Per-project number, shown as `#12`.
 */
number: number, title: string, 
/**
 * Markdown.
 */
description: string, 
/**
 * Free-form tags; `scope::value` labels are shown as two-part badges.
 */
labels: Array<string>, 
/**
 * Its workflow; none: the project's default one.
 */
workflow_id: WorkflowId | null, 
/**
 * The person it's assigned to, who is told about what waits on it.
 */
assignee_id: UserId | null, 
/**
 * The task it was split off, if it is a sub-task.
 */
parent_id: TaskId | null, 
/**
 * A state id of its workflow.
 */
state: string, 
/**
 * When the task entered `state`.
 */
state_entered_at: number, 
/**
 * Its stage within `state`, if the state has stages.
 */
stage: string | null, 
/**
 * Sort key within its column.
 */
position: number, worktree_id: WorktreeId | null, 
/**
 * The branch the task's work happens on; set when it gets a worktree,
 * or chosen up front for the worktree created when work starts.
 */
branch: string | null, 
/**
 * Where the task came from: "manual", or the tracker it was imported
 * from ("jira", "github", "gitlab").
 */
source: string, 
/**
 * The tracker's key of an imported task, e.g. `ENG-926`.
 */
external_ref: string | null, 
/**
 * Tickets and pull requests the task is linked to.
 */
links: Array<TaskLink>, 
/**
 * What one of the task's agents asks the user, until they answer.
 */
question: TaskQuestion | null, created_at: number, updated_at: number, };


export type TaskAssistantMessage = { text: string, attachments: Array<UploadId>, };


/**
 * A task's assistant as its chat shows it.
 */
export type TaskAssistantView = { 
/**
 * The newest conversation, running or parked; none until the first
 * message.
 */
session: AgentSession | null, 
/**
 * Messages waiting for its turn to end.
 */
queued: number, };


/**
 * A button as the task page shows it.
 */
export type TaskButton = { id: string, label: string, input: InputSpec | null, by: PressedBy, 
/**
 * The actions it runs, in order, including those the state it moves the
 * task to runs when the task arrives from here (with their names).
 */
steps: Array<FlowNode>, 
/**
 * Where it moves the task in the end, if anywhere.
 */
to: string | null, };


/**
 * A comment on an imported task's issue, as the last sync saw it.
 */
export type TaskComment = { source_id: ImportSourceId, external_id: string, task_id: TaskId, 
/**
 * The tracker's id of the author ([`ExternalPerson::id`]).
 */
author_id: string, author_name: string, 
/**
 * The Stithy user the author is, when the source maps them.
 */
user_id: UserId | null, body: string, url: string | null, created_at: number, updated_at: number, };


export type TaskDetail = { documents: Array<DocumentSummary>, 
/**
 * Buttons of the current state.
 */
buttons: Array<TaskButton>, 
/**
 * The workflow's commands running for it.
 */
commands: Array<CommandRun>, 
/**
 * Its open terminals.
 */
terminals: Array<TaskTerminal>, 
/**
 * A terminal may be opened in the project's sandbox.
 */
terminal_sandbox: boolean, 
/**
 * The task it was split off.
 */
parent: RelatedTask | null, 
/**
 * The tasks split off it, by number.
 */
sub_tasks: Array<RelatedTask>, id: TaskId, project_id: ProjectId, 
/**
 * Per-project number, shown as `#12`.
 */
number: number, title: string, 
/**
 * Markdown.
 */
description: string, 
/**
 * Free-form tags; `scope::value` labels are shown as two-part badges.
 */
labels: Array<string>, 
/**
 * Its workflow; none: the project's default one.
 */
workflow_id: WorkflowId | null, 
/**
 * The person it's assigned to, who is told about what waits on it.
 */
assignee_id: UserId | null, 
/**
 * The task it was split off, if it is a sub-task.
 */
parent_id: TaskId | null, 
/**
 * A state id of its workflow.
 */
state: string, 
/**
 * When the task entered `state`.
 */
state_entered_at: number, 
/**
 * Its stage within `state`, if the state has stages.
 */
stage: string | null, 
/**
 * Sort key within its column.
 */
position: number, worktree_id: WorktreeId | null, 
/**
 * The branch the task's work happens on; set when it gets a worktree,
 * or chosen up front for the worktree created when work starts.
 */
branch: string | null, 
/**
 * Where the task came from: "manual", or the tracker it was imported
 * from ("jira", "github", "gitlab").
 */
source: string, 
/**
 * The tracker's key of an imported task, e.g. `ENG-926`.
 */
external_ref: string | null, 
/**
 * Tickets and pull requests the task is linked to.
 */
links: Array<TaskLink>, 
/**
 * What one of the task's agents asks the user, until they answer.
 */
question: TaskQuestion | null, created_at: number, updated_at: number, };


/**
 * One version of a named task document, e.g. the plan.
 */
export type TaskDocument = { id: DocumentId, task_id: TaskId, name: string, version: number, content: string, 
/**
 * "user:<name>" or "agent:#<session number>".
 */
author: string, created_at: number, };


/**
 * An entry in a task's activity log ("documentation of progress").
 */
export type TaskEvent = { id: TaskEventId, task_id: TaskId, kind: TaskEventKind, message: string, actor: string, session_id: SessionId | null, created_at: number, };


export type TaskEventId = string;


export type TaskEventKind = "created" | "moved" | "transition" | "action_failed" | "document" | "session_started" | "note" | "edited" | "question" | "gate";


export type TaskFact = { id: TaskId, title: string, state: string, 
/**
 * Its newest session.
 */
session: SessionId | null, };


/**
 * A task's file as the web UI sees it.
 */
export type TaskFile = { id: UploadId, name: string, media_type: string, size: number, added_by: string, created_at: number, 
/**
 * Which models may read it.
 */
label: Label, };


/**
 * What pauses a task's agents, for its page.
 */
export type TaskHold = { plugin: string, reason: string, 
/**
 * What a person can do about it: a view of the plugin.
 */
action: HoldAction | null, };


export type TaskId = string;


/**
 * A ticket or pull/merge request a task is linked to, shown as a badge on its card.
 */
export type TaskLink = { id: TaskLinkId, task_id: TaskId, kind: LinkKind, 
/**
 * "jira", "github", "gitlab", or "web" for links nothing refreshes.
 */
provider: string, 
/**
 * Unique per provider: `ENG-926`, `owner/repo#12`, `group/project!7`.
 */
external_id: string, url: string, title: string, 
/**
 * Pull requests: open, draft, merged or closed. Tickets: the tracker's status name.
 */
state: string, 
/**
 * Tickets: todo, active or done (the status' category), for the badge color.
 */
phase: "todo" | "active" | "done" | null, 
/**
 * Pull requests: success, failure or pending, when the forge reports checks.
 */
ci: "success" | "failure" | "pending" | null, created_at: number, updated_at: number, };


export type TaskLinkId = string;


/**
 * A version of an agent's output on a task, e.g. a test log or a screenshot.
 * Its content is fetched on its own.
 */
export type TaskOutput = { id: OutputId, task_id: TaskId, 
/**
 * Outputs of the same name are versions of one another.
 */
name: string, version: number, kind: OutputKind, media_type: string, 
/**
 * The name to save it as, e.g. `test-log.txt`.
 */
file_name: string, size: number, 
/**
 * "agent:#<n>" or "user:<name>".
 */
author: string, session_id: SessionId | null, created_at: number, };


/**
 * What an agent asks the user about a task, until they answer: one to four
 * questions at once (like Claude Code's `AskUserQuestion`), each answered by
 * its options or in the user's own words.
 */
export type TaskQuestion = { questions: Array<Question>, 
/**
 * The session that asked; the answer goes to it.
 */
session_id: SessionId | null, };


export type TaskRef = { id: TaskId, number: number, title: string, state: string, state_name: string, 
/**
 * Who the task is assigned to, if anyone.
 */
assignee_id: UserId | null, 
/**
 * This agent's question waits on the task for an answer: it needs
 * someone as much as one waiting in its terminal.
 */
asks: boolean, };


export type TaskRound = { id: RoundId, task_id: TaskId, 
/**
 * Which loop it belongs to (a workflow can have several), e.g. `review`.
 */
loop: string, 
/**
 * Rounds count up within a series; a series ends with an approval or a
 * handover at the limit, and the next round starts a new one.
 */
series: number, number: number, verdict: Verdict, 
/**
 * The reviewer's written review (Markdown).
 */
review: string, reviewer_session_id: SessionId | null, builder_session_id: SessionId | null, 
/**
 * The `summary` document's version the builder had written by then.
 */
summary_version: number | null, 
/**
 * The workflow's round limit when it was recorded.
 */
limit: number | null, 
/**
 * The limit was reached: the task went to a person instead of back to the builder.
 */
handed_over: boolean, 
/**
 * When the reviewer started.
 */
started_at: number, ended_at: number, };


/**
 * A task worktree's files at one moment, kept as a git commit.
 */
export type TaskSnapshot = { id: SnapshotId, task_id: TaskId, worktree_id: WorktreeId, 
/**
 * The commit holding the files.
 */
commit: string, tree: string, 
/**
 * What the task's changes were compared against then.
 */
base_commit: string, reason: SnapshotReason, session_id: SessionId | null, created_at: number, };


/**
 * A terminal someone opened on a task to look at something or run commands
 * by hand: the account's own shell in the task's worktree. What it showed
 * is kept on the task when it ends.
 */
export type TaskTerminal = { id: TaskTerminalId, task_id: TaskId, 
/**
 * "Terminal 2" is the task's second.
 */
number: number, 
/**
 * Its name in the multiplexer.
 */
terminal: string, 
/**
 * Where it started.
 */
cwd: string, 
/**
 * It runs in the project's sandbox.
 */
sandboxed: boolean, 
/**
 * Who opened it (an actor, e.g. `user:<id>`).
 */
opened_by: string, 
/**
 * Its log, saved as one of the task's outputs when it ended.
 */
output_id: OutputId | null, started_at: number, ended_at: number | null, };


export type TaskTerminalId = string;


export type TaskTerminalView = { 
/**
 * What an SSH user runs to attach to it.
 */
attach_command: string, id: TaskTerminalId, task_id: TaskId, 
/**
 * "Terminal 2" is the task's second.
 */
number: number, 
/**
 * Its name in the multiplexer.
 */
terminal: string, 
/**
 * Where it started.
 */
cwd: string, 
/**
 * It runs in the project's sandbox.
 */
sandboxed: boolean, 
/**
 * Who opened it (an actor, e.g. `user:<id>`).
 */
opened_by: string, 
/**
 * Its log, saved as one of the task's outputs when it ended.
 */
output_id: OutputId | null, started_at: number, ended_at: number | null, };


/**
 * The tokens a task's sessions used, at API prices.
 */
export type TaskUsage = { total: TokenUsage, 
/**
 * Per workflow place, in the workflow's order.
 */
by_place: Array<PlaceUsage>, by_session: Array<SessionUsage>, };


/**
 * An entry of the team library.
 */
export type TeamEntry = { id: TemplateId, kind: TeamEntryKind, name: string, description: string, version: number, 
/**
 * Who added it.
 */
author: string, 
/**
 * The column names it holds.
 */
columns: Array<string>, 
/**
 * A plugin's item or a plugin, in words (an automation's triggers and steps).
 */
summary?: string, 
/**
 * A plugin's item: its category (`automations/automation`).
 */
category?: string, updated_at: number, 
/**
 * The user may change or remove it (its author or an admin).
 */
can_edit: boolean, 
/**
 * Who it's for, and in words: "Everyone", the group's or the project's name.
 */
scope: TeamScope, scope_name: string, };


/**
 * A new name or description, a new version, or both.
 */
export type TeamEntryChange = { name?: string, description?: string, 
/**
 * Published as the next version (for a block, with `first` and `last`).
 */
workflow?: Workflow, first?: string, last?: string, 
/**
 * Who it's for from now on; one of the user's own is shared with this.
 */
scope?: TeamScope, };


/**
 * An entry as a file, to carry it to another server.
 */
export type TeamEntryFile = { 
/**
 * The file format's version: 1.
 */
stithy_team_library: number, kind: TeamEntryKind, name: string, description: string, 
/**
 * The entry's JSON, as the library keeps it.
 */
spec: unknown, };


/**
 * A file to add as an entry, or as the next version of one.
 */
export type TeamEntryImport = { file: TeamEntryFile, 
/**
 * Its name here; the file's when left out.
 */
name?: string, 
/**
 * Publishes it as the next version of this entry (of the same kind).
 */
entry?: TemplateId, 
/**
 * Who a new entry is for; everyone when left out.
 */
scope?: TeamScope, };


export type TeamEntryKind = "workflow" | "block" | "item" | "plugin";


/**
 * A workflow to save, or columns of it for a block.
 */
export type TeamEntrySave = { kind: TeamEntryKind, name: string, description?: string, workflow: Workflow, 
/**
 * For a block: its first and last column.
 */
first?: string, last?: string, 
/**
 * Who it's for; everyone when left out.
 */
scope?: TeamScope, 
/**
 * Only say what saving would leave behind; save nothing.
 */
dry_run?: boolean, };


/**
 * An entry as saved, and what of the columns stays in their workflow.
 */
export type TeamEntrySaved = { entry?: TeamEntry, issues: Array<BlockIssue>, };


/**
 * Where an item added from the library is.
 */
export type TeamItemAdded = { 
/**
 * The page to open, as its plugin said.
 */
link?: string, };


/**
 * A category of a plugin's items, for the library's pages of its items.
 */
export type TeamItemCategory = { 
/**
 * Its plugin's name.
 */
plugin: string, spec: CatalogCategory, };


/**
 * One of a plugin's things to save to the library, as an item of its category.
 */
export type TeamItemSave = { 
/**
 * `<plugin>/<name>` (`automations/automation`).
 */
category: string, 
/**
 * The thing's id in its plugin.
 */
id: string, 
/**
 * Its name in the library; the plugin's when none.
 */
name?: string, description?: string, 
/**
 * Publishes it as the next version of this entry instead of a new one.
 */
entry?: TemplateId, 
/**
 * Who a new entry is for; everyone when left out.
 */
scope?: TeamScope, };


export type TeamItemUse = { 
/**
 * The project it goes into, for a category whose items go into one.
 */
project?: ProjectId, };


/**
 * Who an entry is for: everyone on the server (neither set), one group of
 * users, or one project's members.
 */
export type TeamScope = { group?: UserGroupId, project?: ProjectId, };


/**
 * A template or block a workflow was made from that has changed.
 */
export type TeamUpdate = { id: string, kind: TeamEntryKind, name: string, 
/**
 * The version the workflow has, and the newest.
 */
from: number, to: number, 
/**
 * What the newer versions changed, in a few words.
 */
summary: string, };


export type TeamUpdateRequest = { workflow: Workflow, 
/**
 * The project it's for (the tutorial's runs with the demo agent).
 */
project?: ProjectId, };


export type TeamUpdatesQuery = { workflow: Workflow, };


export type TemplateId = string;


export type TestEmail = { 
/**
 * Where it went.
 */
to: string, };


/**
 * Tokens of one kind or another, and what they cost at API prices.
 */
export type TokenUsage = { 
/**
 * Input tokens not read from the cache.
 */
input: number, output: number, cache_read: number, cache_write: number, 
/**
 * What the priced tokens cost, in US dollars at the providers' API prices
 * (with a subscription, what they would have cost).
 */
cost_usd: number, 
/**
 * Tokens of models without a known price, not in `cost_usd`.
 */
unpriced_tokens: number, };


/**
 * A tool a plugin offers coding agents.
 */
export type ToolSpec = { 
/**
 * Its name among the plugin's: lowercase letters, digits and `_`.
 */
name: string, 
/**
 * What it does, for the agent to know when to call it.
 */
description: string, 
/**
 * Its arguments, as a JSON Schema object; none: it takes none.
 */
input?: Record<string, unknown>, };


/**
 * How many of the projects' connections to a tracker fail to sync.
 */
export type TrackerFailing = { 
/**
 * The tracker (`github`, `jira`…): the plugin's `tracker`.
 */
tracker: string, connections: number, };


/**
 * What a tracker plugin is, from its manifest's `[tracker]`: which tracker,
 * what its connections do, and how their form is filled in. What it knows
 * of its tracker's references, repositories and webhooks is its code's
 * ([`Importer`]).
 */
export type TrackerInfo = { 
/**
 * Which tracker it is (`github`, `jira-server`): a connection names it,
 * and one plugin at a time is it.
 */
id: string, 
/**
 * Its short name, in the list of trackers and on a connection ("Jira
 * Data Center").
 */
label: string, 
/**
 * Whether its issues become tasks: always, as a connection chooses, or
 * never (it only has pull requests).
 */
issues: IssueImport, 
/**
 * Its issues have types: rules and label renames may use them.
 */
issue_types: boolean, 
/**
 * What a connection may filter the issues it imports by (`[[tracker.filters]]`:
 * a forge's assignee, labels and state), kept in its options' `filters`.
 */
filters: Array<FilterField>, 
/**
 * It hosts code: pull requests of task branches are found, opened and
 * watched there.
 */
pull_requests: boolean, 
/**
 * What its pull requests are called ("merge request").
 */
pull_request: string, 
/**
 * Between a repository and a pull request's number in a link (`acme/app#12`, GitLab's `!`).
 */
pr_separator: string, 
/**
 * Where a connection's webhook is set up there, for its settings; none:
 * it takes no webhooks.
 */
webhooks: string | null, 
/**
 * The connection's address (an API's or a site's).
 */
address: FormField, 
/**
 * Who signs in, when the tracker asks (Jira Cloud's email).
 */
username: FormField | null, 
/**
 * What is imported: a query (JQL), or a repository.
 */
query: FormField, 
/**
 * The token's field: what kind of token, with which rights.
 */
token: FormField, 
/**
 * It also reads pages of sites a project signs in to (Confluence).
 */
pages: PagesInfo | null, };


/**
 * How a harness's agents run.
 */
export type Transport = "terminal" | "acp";


/**
 * What the user has done in the example project, for the tour's steps.
 */
export type TutorialFacts = { 
/**
 * The example tasks by title, with their state.
 */
tasks: Array<TaskFact>, 
/**
 * Line comments written by the user.
 */
user_comments: number, 
/**
 * The user's comments sent to an agent, and those whose code changed since.
 */
comments_sent: number, comments_changed: number, };


/**
 * Why an agent runs without a sandbox.
 */
export type Unsandboxed = "server" | "project" | "agent" | "unavailable";


export type UnservedSource = { source: ImportSourceId, 
/**
 * What it needs: `plugin` (no tracker plugin for it is installed and on).
 */
needs: "plugin", };


/**
 * A newer version of something installed.
 */
export type Update = { version: string, 
/**
 * Why it waits for a person; none: it is installed by itself.
 */
waits?: Wait, 
/**
 * People said "not now" to it.
 */
skipped: boolean, notes?: string, };


/**
 * An upload as the web UI sees it.
 */
export type Upload = { id: UploadId, name: string, media_type: string, size: number, };


export type UploadId = string;


/**
 * What an imported task's tracker has that local edits hold back.
 */
export type Upstream = { source_name: string, 
/**
 * The issue, e.g. `ENG-12`.
 */
key: string, held: Array<HeldValue>, };


/**
 * What a project's agents used, summed by one thing.
 */
export type UsageGroup = { 
/**
 * The place (`state` or `state:stage`), task, session, person, model or
 * workflow id, or the day's first second (UTC); null outside tasks or
 * when unknown.
 */
key: string | null, usage: TokenUsage, };


export type UsageLimit = { 
/**
 * `five_hour`, `seven_day`, `seven_day_opus`, ...
 */
kind: string, used_percent: number, 
/**
 * When it resets (unix seconds).
 */
resets_at: number | null, };


/**
 * What a person allows their plugin, and where.
 */
export type UseSave = { granted: Permissions, 
/**
 * Only in these of their projects; none: in all.
 */
projects?: Array<ProjectId>, };


export type User = { id: UserId, username: Username, 
/**
 * Shown instead of the username where set.
 */
display_name: string | null, is_admin: boolean, 
/**
 * Disabled users cannot log in; their projects and memberships stay.
 */
disabled: boolean, 
/**
 * A service account: never signs in; plugins act as it, automations
 * run as it.
 */
service: boolean, created_at: number, };


export type UserGroupId = string;


/**
 * A new group, or a change to one.
 */
export type UserGroupSave = { name: string, members: Array<UserId>, };


/**
 * A group as the Users page shows it.
 */
export type UserGroupView = { id: UserGroupId, name: string, 
/**
 * Its members; only an admin sees them for groups they aren't in.
 */
members: Array<UserId>, 
/**
 * The user is in it.
 */
mine: boolean, };


export type UserId = string;


/**
 * A user with the runner their agents run on.
 */
export type UserView = { 
/**
 * The name of their default runner ("C's laptop"); none: they have none yet.
 */
runs_as: string | null, id: UserId, username: Username, 
/**
 * Shown instead of the username where set.
 */
display_name: string | null, is_admin: boolean, 
/**
 * Disabled users cannot log in; their projects and memberships stay.
 */
disabled: boolean, 
/**
 * A service account: never signs in; plugins act as it, automations
 * run as it.
 */
service: boolean, created_at: number, };


/**
 * A validated login name: 1–64 chars of `[a-z0-9._-]`, starting with a letter or digit.
 */
export type Username = string;


/**
 * What a reviewer decided in a round.
 */
export type Verdict = "changes" | "approved";


/**
 * A call a plugin's view makes to its plugin's WebAssembly.
 */
export type ViewCall = { 
/**
 * None: the plugin's settings page.
 */
project?: ProjectId, 
/**
 * On a task's tab: the task.
 */
task?: TaskId, 
/**
 * The view making it.
 */
view: string, 
/**
 * What the plugin answers (its `handle`'s `name`).
 */
name: string, args: unknown, };


/**
 * Where a view shows.
 */
export type ViewPlace = "board" | "task" | "task_details" | "page" | "settings" | "project_settings" | "home" | "assistant" | "dialog" | "workflow";


/**
 * A view a plugin brings: its own page from the package's `view/` folder,
 * shown in a sandboxed frame that reaches Stithy only through the bridge.
 */
export type ViewSpec = { 
/**
 * Lowercase letters, digits and `-`, unique among the plugin's views.
 */
id: string, 
/**
 * What the switch, the tab or the header calls it.
 */
name: string, place: ViewPlace, 
/**
 * Its page in the package's `view/` folder; default `index.html`.
 */
entry?: string, 
/**
 * A page or task tab: a call of its plugin's WebAssembly (`view` op
 * or `handle`) answering a number, shown beside its name when above
 * zero ("3 to review"); asked again when the plugin says its views
 * changed. Beside the assistant: whether it shows.
 */
badge?: string, 
/**
 * A page: words in Stithy's texts (a task's description, an agent's
 * answer) that lead to it, as a regular expression (`\bK\d+\b`): they
 * become links to the page with the words as its `at`.
 */
links?: string, 
/**
 * A page: its icon in the menu, one of [`VIEW_ICONS`]; a puzzle piece
 * when none.
 */
icon?: string, 
/**
 * Shown only on a server where more than one person signs in: what
 * is about other people (their budgets, say).
 */
several_people: boolean, };


/**
 * Why an update isn't installed by itself.
 */
export type Wait = "asks_more" | "major" | "pinned" | "approval";


/**
 * A webhook delivery a source got, as its line shows it.
 */
export type WebhookSeen = { source: ImportSourceId, at: number, 
/**
 * What happened ("pull_request_review (approved) on #212").
 */
summary: string, };


export type Workflow = { name: string, 
/**
 * Board columns, left to right.
 */
states: Array<WorkflowState>, 
/**
 * State of newly created tasks.
 */
initial: string, nodes: Array<FlowNode>, edges: Array<FlowEdge>, 
/**
 * Allow moving a task to any state by hand (the task's "Move to"); such moves run no buttons.
 */
free_moves: boolean, 
/**
 * The team templates and blocks it was made from, for updates.
 */
origins?: Array<WorkflowOrigin>, };


/**
 * A building block of a workflow.
 */
export type WorkflowBlock = "plan" | "review" | "ai_review" | "pull_request";


export type WorkflowId = string;


/**
 * A team template or block a workflow was made from, or a built-in block
 * added to it.
 */
export type WorkflowOrigin = { "kind": "workflow", id: string, name: string, version: number, } | { "kind": "block", id: string, name: string, version: number, place: BlockPlace, } | { "kind": "builtin", block: WorkflowBlock, name: string, place: BlockPlace, };


/**
 * A workflow change the assistant or a plugin's agent proposed, waiting
 * for a person to apply it.
 */
export type WorkflowProposal = { 
/**
 * Which of the project's workflows it changes; none: the default.
 */
workflow_id?: WorkflowId, 
/**
 * A workflow to add to the project, rather than a change to one it has.
 */
new: boolean, workflow: Workflow, 
/**
 * What changes and why, in the proposer's words.
 */
summary: string, 
/**
 * The changes one by one, with the friction behind them (a review's).
 */
changes: Array<ProposedChange>, 
/**
 * The session that proposed it.
 */
session_id: SessionId | null, 
/**
 * The plugin whose agent proposed it (`workflows.propose`); none: the assistant.
 */
plugin?: string, created_at: number, };


/**
 * Sends imported items that match to one of the project's workflows.
 */
export type WorkflowRule = { field: RuleField, 
/**
 * Compared without regard to case.
 */
value: string, workflow_id: WorkflowId, };


/**
 * A step of the work inside a state, e.g. "Check commits" in "Pull request".
 */
export type WorkflowStage = { id: string, name: string, };


export type WorkflowState = { id: string, name: string, 
/**
 * Steps of the work inside this state, in order: one column on the
 * board, its cards grouped by stage. A task entering the state starts
 * in the first one.
 */
stages?: Array<WorkflowStage>, };


/**
 * A git worktree of a project. The main working tree is a worktree too
 * (`is_main`), so sessions always run in exactly one worktree.
 */
export type Worktree = { id: WorktreeId, project_id: ProjectId, name: string, path: string, 
/**
 * None for a detached HEAD.
 */
branch: string | null, base_ref: string | null, is_main: boolean, created_at: number, };


/**
 * Where a task's work happens. Either way the task gets its own branch.
 */
export type WorktreeChoice = { "mode": "new", branch?: string, } | { "mode": "existing", worktree_id: WorktreeId, branch?: string, };


export type WorktreeId = string;


export type WorktreeView = { status: GitStatus | null, id: WorktreeId, project_id: ProjectId, name: string, path: string, 
/**
 * None for a detached HEAD.
 */
branch: string | null, base_ref: string | null, is_main: boolean, created_at: number, };
