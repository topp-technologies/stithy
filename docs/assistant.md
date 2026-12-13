# The assistant and agent tools

## Agent tools (the Stithy MCP server)

Every session Stithy starts gets Stithy's tools:

| Agent | How |
| --- | --- |
| Claude Code | An MCP server, `stithyd mcp`, passed with `--mcp-config` and allowed in its permissions |
| Agents over ACP | The same MCP server, given in the session |
| pi, Oh My Pi | Extension tools (`stithy_*`) |

Agents working in a project also get the tools of the [plugins](plugins.md)
used there, named after their plugin (`deploy_desk_deploy_status`). The
assistants keep to Stithy's own.

A session on a task also gets a short system prompt that says which task it
works on, with a short list of the project's [knowledge](knowledge.md).

| Tool | What it does |
| --- | --- |
| `get_task` | The task's title, description, state, documents, and the buttons the agent may press |
| `get_task_document`, `set_task_document` | Read or save a document version (Markdown) |
| `add_task_note` | Add a note to the activity log |
| `report_failure` | Say it couldn't do what it was asked, and why (see below) |
| `choose` | Only for an agent a **Decide with an agent** step started: take one of the step's ways, with why ([Nodes](workflow-nodes.md#decide-with-an-agent)) |
| `add_task_output` | Attach a test log, a screenshot or a file to the task (up to 5 MB) |
| `add_review_comment` | Comment on lines of the task's code. A reviewer's comments go back with its review |
| `get_review_threads` | The task's review comments as threads: id, place, text, replies, open or resolved |
| `reply_to_review_comment` | Answer a thread. The agent that worked on a comment says `fixed`, `wont_fix` or `question` |
| `resolve_review_comment` | Close a thread. Only the task's reviewer, for the threads a reviewer opened |
| `get_pr_comments`, `assess_pr_comments` | Read the open comments on the task's pull request. Give each an assessment, a recommendation (change, reply, skip) and a draft reply |
| `ask_user` | Ask the user, for harnesses without their own question tool ([below](#questions-to-the-user)) |
| `knowledge_search`, `knowledge_get` | Search the project's [knowledge](knowledge.md) and read entries in full |
| `knowledge_propose` | Propose a fact for the knowledge, with its source. A person reviews it |
| `run_task_transition` | Press a button agents may press (`by: agents` or `both`) |
| `plugin_guide` | How to build a plugin, or one of the view SDK's files (`stithy.d.ts`, `api.d.ts`, `components.js`, `plugin.wit`) |
| `spawn_session` | Start a separate session: in the same worktree, a new one, or a named one, with any harness or library agent |
| `list_spawned_sessions`, `wait_for_session`, `send_to_session`, `stop_session` | Coordinate the sessions it spawned |
| `run_subagent` | For a library agent with sub-agents: start one and wait for its answer |

**`report_failure`** ends the agent's turn as failed, not done:

- On a task, the workflow's **Agent failed** trigger fires instead of
  **Agent finished**, with the reason as `{{input}}`. Without such a
  trigger, a note says "Couldn't finish: …".
- In an automation, the step goes on by **If it fails**, with the reason as
  `{{output}}`.
- A new turn starts without it.

**Spawned sessions** are full sessions, shown under their parent as
"spawned". They nest at most two levels deep, with at most three running
helpers per session.

**Authentication.** The tools use the session's own token from the agent's
environment (`STITHY_HOOK_TOKEN`). Tokens never appear on command lines.

### Questions to the user

Agents ask with their harness's own question tool where it has one (Claude
Code's `AskUserQuestion`). Harnesses without one (pi, and Oh My Pi, whose
own `ask` is turned off) get `ask_user`, which takes the same shape.

| Where | What happens |
| --- | --- |
| A task's agent | The questions go on the task. The agent is told the user was asked, and ends its turn |
| A chat outside a task | The agent waits. The questions show on its session (and in the assistant's panel), and the answers go back as the tool's result |
| A terminal outside a task | It asks on its screen |

**The shape.** One to four questions at a time. Each is one line, with an
optional short `header` and `description` (Markdown), and either:

- no options, so the user answers in a text box, or
- up to four `options` (`{label, description?}`). One may be recommended
  (Claude Code: a label ending in "(Recommended)", `ask_user`: the
  `recommended` label), and several may be picked (`multiSelect` or
  `multi_select`).

The user picks options, or writes something else as the last choice. A
question left with nothing picked is skipped: the agent goes on as it sees
fit.

**On a task**, the questions show at the top of the task, and the card says
**Asks you** until they are answered or dismissed. New questions replace
open ones. The answers go to the agent as its next prompt, show in the
task's activity, and are kept in the project's [knowledge](knowledge.md) as
decisions.

## The assistant

Each project has one assistant. You talk to it about the board, or about a
single task. It is the same agent with the same settings. Only what it sees
and which tools it has differ.

- It acts only when you write to it. Nothing wakes it by itself.
- Agents' questions come straight to you, not through it.
- **Settings**: Project settings → **Assistant** sets its harness, model,
  profile, mode and extra instructions (e.g. how the project names tasks).
  They apply to the next conversation. A smaller model is usually enough.

### On the board

The **Assistant** button at the bottom right of every project page opens a
conversation. On a wide screen it is a panel beside the page, which stays
from page to page until you close it. On a phone it is a page of its own.

- A line above the prompt says what it is doing. Its mode, context and plan
  usage show under the prompt.
- It is an agent session without a task, in the project's main checkout (in
  a bare layout, the default branch's worktree, or one named `assistant`).
  It reads the code to answer questions, and is told not to change it.
- **+** stops the running conversation and starts afresh.
- Its actions show in the tasks' activity as `assistant:#N`.

| Tool | What it does |
| --- | --- |
| `list_tasks` | The tasks (filtered by state, label or text) with their agents |
| `get_task` | One task: description, documents, buttons, agents, recent activity |
| `create_task`, `update_task` | Create a task (optionally in a state), or change its title, description or labels |
| `move_task` | Move a task, as by hand: it presses the button that leads there, or moves freely if the workflow allows it |
| `press_task_button` | Press any button of the task's state, e.g. "Start planning" |
| `add_task_note` | A note in a task's activity |
| `list_sessions` | The project's running agents and what they do |
| `get_workflow`, `propose_workflow` | The workflow as JSON with a guide to it. Propose a changed or a new one |
| `list_agents`, `create_agent` | The library agents. Add one to the project's agents (always in the sandbox), when the person may change them |
| `automations_list`, `automations_propose` | The project's automations. Propose a new one or a change ([Automations](automations.md#with-the-assistant)) |
| `marketplace_search` | Search the [marketplace](plugins.md#the-marketplace): plugins, workflows, blocks, automations |
| `marketplace_propose` | Show you something in the marketplace, with why. You install it yourself. **Dismiss** tells it no |
| `plugin_collections` | Your plugin collections, their plugins and open development sessions |
| `develop_plugin` | Have an agent build or change a plugin for what Stithy doesn't do ([Plugins the assistant has built](plugins.md#plugins-the-assistant-has-built)) |
| `plugin_session_status`, `send_to_plugin_session` | How a plugin's development session is doing, and send it more |

**Proposals never apply themselves.**

- **A changed workflow** opens at once on the workflow editor's canvas, as
  unsaved changes (on a wide screen; elsewhere use **Open in editor** on its
  card). Change what you like, then **Apply** or **Discard**. Undo brings
  back what was there before.
- **A new workflow** shows its columns. **Add workflow** adds it and opens
  it in the editor.
- **An automation** shows as a card with **Open in the editor**, **Reply**
  and **Discard**.

The assistant is told what you did.

### On a task

Every task has a chat with the assistant: the **Assistant** tab on the task
page. The empty chat suggests what to ask:

| You say | It does |
| --- | --- |
| *Where are we? Why did the reviewer ask for changes?* | Reads the task, its activity, agents, review rounds and worktree (read-only git), as far as the question needs |
| *Please also handle empty input.* | Passes the request to where it belongs. Before work starts, it changes the plan or description. While an agent works, it sends the request to that agent. When the task waits for a review, it sends the work back with your words |
| *Accept it. Push.* | Presses the matching workflow button. It asks first when it would only be guessing |
| *Rename it, label it bug, note a follow-up task.* | Updates the task, or creates one in the first state |
| *We always use pnpm.* | Proposes the rule for the project's [knowledge](knowledge.md) |

It never writes code itself. Every turn starts with your message, so it may
use all its tools, including buttons meant for you. Permission prompts stay
yours.

**Tokens.** On a task the assistant costs nothing until it's needed:

- Its session starts with your first message.
- It is parked (stopped) after 30 idle minutes, and when the task reaches
  the last state or goes back to the first. Your next message resumes the
  conversation.
- Each message starts with one line from Stithy: where the task is, and how
  many activity entries are new. It never gets a dump of the activity.
- Messages sent while it's busy wait for its turn to end.

The chat's **+** starts a new conversation. The assistant runs in the
task's worktree, and shows among the task's sessions with an *assistant*
badge. It isn't one of the task's agents for the workflow: its turns fire no
"agent finished" triggers.

**Knowledge.** Every answer you give it is kept in the knowledge as an
accepted **Decision**. It proposes rules you state in passing, and searches
the knowledge when a question comes up.

**Its tools on a task:** `get_task`, `get_task_document`, `get_activity`,
`get_review`, `list_agents`, `read_agent`, `add_task_note`,
`knowledge_search`, `knowledge_get`, `knowledge_propose`, `update_task`,
`write_task_document`, `create_task`, `split_task`, and `note_friction`
(when you complain about how the work went, which
[Workflow health](workflows.md#the-workflow-learns) counts).

**Splitting a task.** Ask it to split the task ("split it into the form and
the API"), and it calls `split_task`:

- Each sub-task becomes a task of its own, in the same workflow's first
  column.
- The task page lists them under **Sub-tasks**. A sub-task says **Part of
  #N**, and the parent's card shows how many it has.
- A sub-task's branch starts from the parent's branch, if it has one.
  Nothing is merged back by itself, so bring the work together with a pull
  request or a merge.
- Deleting the parent leaves its sub-tasks as plain tasks.
