# Agents

A ready-made agent is defined once, and picked wherever a session starts. It
has a harness, optionally a model, profile and mode, its instructions, the
other agents it can hand work to (its sub-agents), and what it may do:
**read only** or **can change files**.

Agents live under Settings → Agents and apply to every project. Admins edit
them (on a server of one person, that is you). **Add example: Code
reviewer** adds a read-only reviewer to start from.

## Make an agent

Settings → Agents → **New agent**:

| Field | What |
| --- | --- |
| **Name** and **Description** | E.g. `security-reviewer`, and what it is for. Agents that hand on work read the description to pick one |
| **Harness** | The agent program. Optionally a **Model**, **Profile** and **Mode**, else the harness's defaults |
| **What it may do** | Read only, or can change files |
| **Instructions** | Markdown: its role, what to look at, how to report |
| **Sub-agents it can hand work to** | Other agents it may call for part of the work, whatever their harness |
| **Tools from plugins** | Which of the [plugins'](plugins.md) tools it gets. All are ticked until you untick one, or a whole plugin |

**Sub-agents.** The agent gets Stithy's `run_subagent` tool, which lists
them with their descriptions. Each sub-agent runs as a session of its own in
the same worktree, under the one that called it. Its last message is the
tool's answer.

Then pick it where a session starts:

- **Start a session** on a task, or a new session on the Agents page,
- a workflow step's **Agent** (`start_session` with `agent` in the
  [graph](workflow-nodes.md)), or the dialog of a button that starts one,
- an automation's **Library agent**,
- other agents: `spawn_session` takes an `agent`, and `get_task` lists them
  ([Agent tools](assistant.md#agent-tools-the-stithy-mcp-server)).

A session remembers its agent. Resuming or forking it uses the agent as it
is then. If the agent was deleted, it continues as a plain session.

**What Stithy doesn't keep.** Instructions for every session, skills and
MCP servers stay in the harness's own files (`CLAUDE.md`, `AGENTS.md`,
`skills/`, `.mcp.json`…), where the harness reads them as always. Claude
Code's questions at the start (trust the folder, use the project's
`.mcp.json` servers) are answered yes, since the project is the one it was
set up for. What tasks learn is Stithy's: the project's
[knowledge](knowledge.md).

## How sessions get it

Nothing is written to the harnesses' own config (`~/.claude`, `~/.pi`,
`~/.omp`, the repository). Each session gets its part on the command line:

| | Claude Code | pi | Oh My Pi |
| --- | --- | --- | --- |
| Instructions | `--append-system-prompt` | `--append-system-prompt` | `--append-system-prompt` |
| Sub-agents | `--agents` | Not available | Not available |
| Read only | `permissions.deny` for Edit, Write, MultiEdit, NotebookEdit, and Stithy's PreToolUse hook | `--exclude-tools edit,write`, and Stithy's extension | Stithy's omp extension (no editing tools, read-only commands only) |

**Read only** is enforced by Stithy, whatever the agent's mode:

- File editing tools are off.
- Shell commands run only when every part of them only reads (`cat`,
  `grep`, `find`, `ls`, `git log`/`diff`/`show`…, with no redirects into
  files). These are the same rules as pi's plan mode.
- So a read-only agent isn't asked before reading files or running
  commands. It works unattended, for example in a nightly
  [automation](automations.md).
- In a [sandbox](sandbox.md), its worktree is read-only too.

It guards against mistakes. It is not a jail: an agent can still reach the
network, or MCP tools that change things.

## Profiles and models

A **profile** (Settings → Agents → Profiles) is a set of launch options: a
model, a permission mode, thinking, extra settings, and whether it **runs
as** a chat (the default) or in a terminal. Pick one when you start a
session, in an agent or in a workflow step. It applies to that session only.
The harness's own settings stay as they are.

**Models** (Settings → Agents → Models) limits which models sessions may use
per harness, for example when your key covers only some. It applies to
every session, including forks, workflow steps and spawned sessions. A
default model is used when a session picks none.

## Sessions

- A session can be **forked**, optionally into another worktree.
- An exited session can be **resumed**.
- Sub-agents an agent starts are listed under it.

**Usage limits are waited out.** An agent stopped by its plan's or
provider's limit (Claude Code's 5-hour or weekly limit, a 429 from the
model) waits without moving its task on, and goes on by itself when the
limit resets. **Don't continue** turns that off for one session, and
Settings → Agents for all.

<!-- not on the site -->
## Agents of one project

The API also keeps agents for a single project
(`POST /api/library?project=<id>`), which replace a global agent of the same
name there. The tutorial's example project uses this for its demo reviewer.
There is no page for them.
<!-- /not on the site -->
