# Workflow nodes

Every node of a workflow's [canvas](workflows.md#the-canvas), and the
workflow as JSON.

- A chain starts at a [trigger](#triggers) and runs its [actions](#actions)
  in order.
- [Gates](#gates) guard a state.
- [Templates](#templates) put the task into prompts and messages.

## Triggers

Triggers start a chain.

| Trigger | Type | Fires when |
| --- | --- | --- |
| [Button](#button) | `button` | Someone presses it on the task |
| [Task entered the state](#task-entered-the-state) | `entered` | The task arrives (with `from`: only from those states) |
| Waiting longer than | `waited` | The task has been in the state longer than `minutes`. Once each time it comes there |
| Issue closed upstream | `issue_closed` | The issue the task was imported from was closed on its tracker |
| New comment upstream | `issue_commented` | Someone commented on that issue. The comments are `{{input}}` |
| [Pull request activity](#pull-request-activity) | `pull_request` | Something happened on the task's pull request |
| [Branch activity](#branch-activity) | `branch` | Something happened on the task's branch |
| [Agent triggers](#the-agent-triggers) | | An agent of the task finished, failed, needs you or exited |

**Waiting longer than** is checked every `timer_secs` seconds (30). Work on
a schedule belongs in an [automation](automations.md).

**Issues upstream.** A sync notices a closed issue even when the connection
asks only for open issues. A sync never moves a task by itself. A chain like
*Issue closed upstream → Move to Done* does. The sync button next to the
ticket on the task page refreshes one task now.

### Button

A button on the task, with the node's label, on its page and on its card
when it is your turn.

- `input` asks for text (`{{input}}` in templates).
- `by` says who presses it: `people` (the default), `agents` (through their
  tools) or `both`.

A person sees only buttons that are theirs to press. During an AI review,
Approve and Request changes are the reviewer's, so the task shows no
buttons until the review is yours.

### Task entered the state

`entered` fires when the task arrives, from anywhere, or only from the
states in `from` ("Arrives from Plan review").

When the task arrived through a button, the chain:

- gets the button's `{{input}}` and the round it recorded (`{{round.*}}`),
- runs as the person who pressed it.

If the chain fails, the task goes back to the state it came from, and the
error is logged.

Limited to stages, it fires when the task arrives in one of them, also from
another stage. `from` may name a stage as `state:stage`.

### Pull request activity

`pull_request`, with `on` one of:

| `on` | When |
| --- | --- |
| `comments` | New comments, or a review asking for changes. Fires once the newest is 30 seconds old |
| `approved`, `merged`, `closed` | The pull request was approved, merged or closed |
| `commits` | Someone else pushed to the branch |
| `checks_failed`, `checks_passed` | The CI of its newest commit. `{{input}}` lists failed checks with links |

See [Pull requests](review.md#pull-requests).

### Branch activity

`branch`, with `on` one of:

| `on` | When |
| --- | --- |
| `behind` | The default branch on `origin` got commits the branch lacks. `{{input}}` lists up to 20 |
| `checks_failed`, `checks_passed` | The CI of the branch's pushed head, while the task has no open pull request |

### The agent triggers

| Trigger | Fires when |
| --- | --- |
| **Agent finished** | An agent of the task went from working to idle |
| **Agent failed** | It ended its turn saying it couldn't do it (with its tool `report_failure`). The reason is `{{input}}`. Agent finished doesn't fire then |
| **Agent needs you** | A permission prompt or a question |
| **Session exited** | The agent's process ended |
| **Spawned sessions done** | Every session an agent spawned has finished |

They can be limited to agents with a `role`.

A turn ended by a usage limit or a failed model call isn't finished: the
agent needs you, and the task stays. After a usage limit, the agent goes on
by itself once the limit resets (Settings → Agents → Usage limits).

## Actions

Actions run in order. Each goes on by how it ended:

- **Then** when it did its part,
- **If it fails** when it didn't. The error is logged, and `{{output}}` is
  what went wrong.

A failure with nothing connected to **If it fails** stops the chain, and the
task stays where it was.

Only steps that can fail have **If it fails**: those that start or wait for
an agent, run a command, call git, a forge or a tracker, a plugin's step
that says it can, and **Move the task**. The other steps only change
Stithy's own data. When one of them fails, the chain stops and the timeline
says why.

| Action | Type | What it does |
| --- | --- | --- |
| Set up a worktree | `ensure_worktree` | Creates the task's worktree, unless it has one. `name` template for the folder (default `task-{{task.number}}-{{task.slug}}`), and `base` |
| [Start an agent session](#start-an-agent-session) | `start_session` | Starts an agent in the task's worktree |
| Send a prompt | `send_prompt` | Sends `prompt` to the task's newest running session (with `role`). `at_most` limits how often, e.g. 1 for a one-time reminder |
| [Change the mode](#change-the-mode) | `set_mode` | Switches the newest running session (with `role`) to `mode` |
| Save the answer as a document | `capture_document` | Saves the newest session's last answer (with `role`) as `name`, unless that document was written since the task entered its state |
| Stop the sessions | `stop_sessions` | All, or only those with `role` |
| [Record a review round](#record-a-review-round) | `record_round` | Records a review's verdict and line comments |
| Commit everything | `commit` | Commits all changes in the worktree as one commit (`message`, default the task's title). Nothing to commit is fine |
| Push the branch | `push` | Pushes the task's branch to `remote` (default `origin`), on the task's runner with its git credentials. Uncommitted changes stop it |
| [Open a pull request](#open-a-pull-request) | `open_pull_request` | Opens a pull request, unless the task has an open one |
| Post the replies | `post_replies` | Posts the replies to pull request comments that the person approved |
| [Set the ticket's status](#set-the-tickets-status) | `set_ticket_status` | Moves the imported issue to `status` on its tracker |
| [Run a command](#run-a-command) | `run_command` | Runs a shell command in the worktree |
| Set the stage | `set_stage` | Moves the task to `stage` of its state. The stage's "Task entered" chains run after it |
| [If](#if) | `if` | Goes on by **Yes** or **No** |
| [Decide with an agent](#decide-with-an-agent) | `decide` | An agent picks one of several ways |
| [Decide with a script](#decide-with-a-script) | `decide_by_script` | Your command picks one of several ways |
| [Move the task](#move-the-task) | `move_to` | Moves the task to another state |

### Start an agent session

`start_session` runs in the task's worktree, and creates it first if
needed.

| Setting | What |
| --- | --- |
| `harness`, `prompt` | The agent program, and the prompt (a template) |
| `agent` | A [library agent](library.md). Its harness wins. Its model, profile and mode apply where the node leaves them open |
| `role` | Such as `builder` or `reviewer`. Later steps and triggers pick the agent by it |
| `wait` | On (the default for new ones): what follows goes on once its turn ends, with its answer as `{{output}}`, or by If it fails when it says it couldn't or exits. Off: what follows goes on as soon as it starts |
| `follow_up` | A template. If a session with the same `role` runs, it gets this prompt instead, and no new agent starts |
| `model`, `profile`, `mode` | What it starts with ([Modes](#modes)) |
| `leave_out` | Plugin tools the agent doesn't get: a tool's name, or a plugin's id for all its tools (**Tools from plugins** in the editor) |

### Change the mode

`set_mode` switches to `manual`, `acceptEdits`, `plan` or `auto`:

| Harness | How |
| --- | --- |
| Claude Code | Shift+Tab, as a person would. Fails while it shows a question or dialog |
| pi | `plan` for `plan`, `default` for the rest |
| Oh My Pi | `plan` for `plan`, `write` for `acceptEdits`, `always-ask` for `manual`, `yolo` for the rest |

### Record a review round

`record_round` records `verdict` (`changes` or `approved`), the button's
input as the written review, and the reviewer's line comments since the last
round.

With `limit` and `then`, the round that reaches the limit with changes
requested moves the task to `then` (and `then_stage`) instead. It skips the
rest of the chain and sends a push notification. Rounds are counted per
`loop` (default `review`). An approval or a handover ends a series.

### Open a pull request

`open_pull_request` opens the pull request on the project's forge:

- `title` and `body` are templates. They default to the task's title and
  its `summary` document.
- `base` defaults to the repository's default branch. `draft` opens a
  draft.
- Or `command` runs in the worktree and links the pull request URL it
  prints (e.g. `gh pr create --fill`).

### Set the ticket's status

`set_ticket_status` moves the imported issue to `status` (a template):

- on Jira, by the transition that leads to that status (or a transition's
  own name, e.g. *Start work*),
- on GitHub and GitLab, `open` or `closed`.

The badge updates at once, and a close made this way doesn't fire **Issue
closed upstream**. Tasks that weren't imported are left alone. A status the
tracker can't reach fails the step, and the error lists the ones it can.

### Run a command

`run_command` runs `command` with `sh -c` in the task's worktree (the
project's folder without one). It runs on the runner of the person who wrote
it ([Whose account a command runs as](workflows.md#whose-account-a-command-runs-as)),
in the project's sandbox when its agents have one.

- It runs in the background. What follows goes on by **Then** when it
  exited with 0, else by **If it fails**, with its result as `{{output}}`.
- `timeout_minutes` (default 10, at most 120) stops it as a failure.
- `label` names it in the timeline (default "Run a command").
- What follows doesn't run if the task left the state meanwhile, the
  command was stopped, or a restart interrupted it.
- While it runs, the task page shows it with **Stop**.

The command is never a template, so nothing from a task or a tracker can
become shell code. It gets the step before's output on stdin, and these
variables (the same as an automation's command):

| Variable | What |
|---|---|
| `STITHY_INPUT` | The chain's input (a button's text, a tracker's comments) |
| `STITHY_PREVIOUS_OUTPUT` | What the step before passed on (`{{output}}`) |
| `STITHY_TASK_NUMBER`, `STITHY_TASK_TITLE`, `STITHY_TASK_DESCRIPTION` | The task |
| `STITHY_TASK_STATE`, `STITHY_TASK_LABELS` | Its state's id, its labels (comma separated) |
| `STITHY_BRANCH`, `STITHY_WORKTREE` | Its branch, the folder the command runs in |
| `STITHY_PROJECT`, `STITHY_COMMAND_NAME` | The project's name, the step's name |
| `STITHY_DOC_<NAME>` | Each task document, e.g. `STITHY_DOC_PLAN` |
| `STITHY_OUTPUT` | A file. What the command writes there is its result |

**Its result** is what it wrote to `$STITHY_OUTPUT`, else its stdout (at
most 64 KB). After a failure that wrote nothing, it is the last 50 lines of
output. The whole output (the last 64 KB) is saved as a log on the task.

### If

`if` goes on by **Yes** or **No**, depending on whether `value` (a template,
default `{{output}}`) passes `test`:

| `test` | Passes when `value` |
| --- | --- |
| `contains` | contains `pattern`, in any case |
| `matches` | matches the regular expression `pattern`, anywhere, in any case |
| `empty` | is empty |

It passes on what it got. For example, after **Run a command**: *If
`{{output}}` matches `^OK` → Move to Review, else → Send a prompt with the
result.* The timeline says how it decided.

### Decide with an agent

`decide`: an agent looks at the task and takes one of the step's **ways**.

- `choices` lists two to eight ways, each with a `name` and `when` to take
  it, in words. The node has a circle for each.
- `prompt` (a template) says what to judge.
- The agent sees the task's changes and documents, and answers with its
  tool `choose`. Its reason is `{{output}}`.
- It runs read-only, in Plan mode, with the role `decider`, as **Agent**
  says. It stops once it has chosen, and fires no agent triggers.
- If it ends its turn without choosing, it is asked once more. After that,
  or if it fails, the step goes on by **If it fails**.

### Decide with a script

`decide_by_script` is the same, decided by your own `command`. It runs like
**Run a command** (same variables, account, sandbox, log and timeout). The
first line it writes to `$STITHY_OUTPUT` (or else prints) names the way.
An error, a timeout or an unknown way goes on by **If it fails**.

Use it for rules that need no model: how many lines changed, which folders,
a label (`$STITHY_TASK_LABELS`).

### Move the task

`move_to` moves the task to another state. It is usually the last node.
`stage` moves it into a later stage rather than the first, for example a
small change straight to Review · Your review.

Only **If it fails** may follow it. When the [gates](#gates) refuse, the
task stays, and what they said is `{{output}}` (*Move to Code review → if it
fails → Send the builder a prompt: "{{output}}"*). Without such a step, the
button press that ran the chain is refused with the gates' answer.

## Gates

Gates guard a state. Before a task enters it, every gate must say yes.
Add them with a state's **Add trigger**, under *Gates: before a task
enters*. They aren't wired to anything, and can't be in **Any state**.

| Gate | Type | Says yes when |
| --- | --- | --- |
| **CI passed** | `checks_passed` | The CI of the task's pushed branch passed. When it can't tell (no forge, not pushed, CI slower than 30 seconds), it says no, unless `let_through` is set |
| **Require** | `require` | `value` (a template, e.g. `{{doc.summary}}`) passes `test`, as in an **If**. With `not`, it must not pass |
| A plugin's gate | `<plugin>/<kind>` | See [Plugins](plugins.md#using-a-plugins-steps-and-gates) |

`message` replaces the gate's own reason.

**When they are asked.** Every move into the state: buttons, Move to steps,
moving by hand, the bulk bar, chains and the API. A move back to an earlier
state, or within the state, skips them.

**A refused move** leaves the task where it was.

- The page says which gate said no and why.
- The timeline notes it.
- The API answers `409` with `error: "refused"` and the verdicts in
  `refusal`.
- [Workflow health](workflows.md#the-workflow-learns) counts it as friction.

A project owner may **Move anyway**, past the gates. The timeline says so.

## Templates

Prompts, messages and names can use:

| Template | What |
| --- | --- |
| `{{task.number}}`, `{{task.title}}`, `{{task.description}}`, `{{task.slug}}`, `{{task.state}}`, `{{task.stage}}`, `{{project.name}}` | The task and project |
| `{{now}}`, `{{date}}` | In the server's time zone |
| `{{input}}` | What the person pressing the button typed. Their unsent line comments go along after the prompt |
| `{{output}}` | What the step before passed on (a command's result, an error) |
| `{{doc.<name>}}` | A task document, such as `{{doc.plan}}` |
| `{{session.last_message}}` | The agent's last answer |
| `{{task.feedback}}` | What people asked for with the workflow's buttons, such as Request changes and its text |
| `{{task.attachments}}` | Sends the task's files with the prompt: images as pictures where the harness takes them, the rest as paths. Files whose [label](knowledge.md#labels) the model may not read are held back |
| `{{round.number}}`, `{{round.limit}}`, `{{round.review}}`, `{{round.comments}}` | After a review round: its number, the limit, the review and its line comments |
| `{{round.previous}}` | For the reviewer: the previous round's review, with what the builder answered on each comment and whether its code changed |
| `{{pr.url}}`, `{{pr.number}}`, `{{pr.title}}` | The task's pull request |
| `{{pr.comments}}` | The pull request comments the person chose to change the code for |
| `{{pr.new_comments}}` | Open pull request comments nobody has assessed yet, with their ids |

## Modes

`mode` on **Start an agent session** is the mode the agent starts in:

| Harness | Modes |
| --- | --- |
| Claude Code | `manual`, `acceptEdits`, `plan`, `auto`, `dontAsk`, `bypassPermissions` |
| pi | `default`, `plan` |
| Oh My Pi | `always-ask`, `write`, `yolo`, `plan`, `omp-plan` |

**pi** has no modes of its own. Stithy's pi extension adds two:

- `default` is pi as it is: every tool, no approvals.
- `plan` only reads. Edit and write tools are off, and the shell runs only
  read-only commands (`cat`, `grep`, `ls`, `git log`…). It guards against
  mistakes. It is not a sandbox.

**Oh My Pi** has its own approval modes, which Stithy uses as they are:

| Mode | Oh My Pi… |
| --- | --- |
| `always-ask` | asks before editing files and running commands |
| `write` | edits without asking, and asks before commands |
| `yolo` | never asks |
| `plan` | only reads, as Stithy's `plan` for pi |
| `omp-plan` | uses omp's own plan mode, ending in omp's plan review |

With `omp-plan`, a prompt sent meanwhile (such as Request changes) refines
the plan, and carrying on as the builder approves it. The Plan block's
planner starts in `omp-plan` when the workflow runs omp.

## JSON

**Edit as JSON** in the **…** menu shows the raw definition, for copying or
editing by hand.

```json
{
  "name": "My flow",
  "states": [{ "id": "todo", "name": "To do" }, { "id": "doing", "name": "Doing" }],
  "initial": "todo",
  "free_moves": true,
  "nodes": [
    { "id": "go", "state": "todo", "label": "Start", "type": "button",
      "input": { "label": "Instructions", "required": false }, "x": 0, "y": 0 },
    { "id": "mv", "state": "todo", "type": "move_to", "to": "doing", "x": 260, "y": 0 },
    { "id": "arrive", "state": "doing", "type": "entered", "from": ["todo"], "x": 0, "y": 0 },
    { "id": "wt", "state": "doing", "type": "ensure_worktree", "x": 260, "y": 0 },
    { "id": "run", "state": "doing", "type": "start_session", "harness": "claude",
      "prompt": "Work on {{task.title}}.\n\n{{input}}", "x": 520, "y": 0 },
    { "id": "back", "state": "doing", "type": "move_to", "to": "todo", "x": 520, "y": 110 }
  ],
  "edges": [
    { "from": "go", "to": "mv" }, { "from": "arrive", "to": "wt" }, { "from": "wt", "to": "run" },
    { "from": "run", "to": "back", "on": "failed" }
  ]
}
```

- An edge's `on` says how `from` must end for it to go on: `done` (the
  default), `failed`, or an `if`'s `yes` and `no`. Triggers go on by `done`
  only. Nothing follows `move_to`.
- `state` is a state id, or `"*"` for any state. `x` and `y` are the
  position in the lane.
- A node that several arrows lead to runs once, after the nodes they come
  from, if at least one of the arrows goes on.
- A workflow has no loops. Work repeats by moving the task.
