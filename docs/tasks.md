# Tasks

A task is something to do, with the agents that work on it and everything
that happened to it. The [workflow](workflows.md) decides which columns
(states) it passes through and what happens in them.

A task has:

- a title and a Markdown description,
- labels, such as `bug`, or scoped like `area::backend` (shown as a
  two-part badge),
- a workflow state,
- optionally its own worktree,
- versioned documents, such as `plan` and `summary`,
- an activity log, and the agent sessions working on it.

The label field offers the project's labels as you type. Project settings →
Labels lists them and can take one off every task.

## The board

The board shows a project's tasks through its **views**. Views are plugins:
**Whose turn** (the board's home) and **Table** come with Stithy, the
[marketplace](plugins.md#the-marketplace)'s **Board & tasks** has more, and
you can write your own. With two or more views, buttons above the board
switch between them (on a phone with more than two, a list). With none, the
board leads to the marketplace.

Tasks move on by their workflow's buttons ("Start planning", "Approve
plan", "Accept"), on the board or on the task's page. There is no dragging.

### Whose turn

It shows whose turn it is, across all of the project's workflows:

| Section | What is in it |
| --- | --- |
| **Your turn** | Tasks waiting for you, oldest first: an agent asks something, or a task between the backlog and done has no agent at work |
| **Stuck** | No sign of progress from its agent for 15 minutes, its agent failed, or it waited for you for two days. The card says which |
| **Agents working** | One row per task, with the agent and what it does |
| **Someone else's turn** | Where several people sign in: tasks assigned to others whose turn it is, and tasks waiting for a pull request's reviewers |
| **Up next** | The top of [the backlog](#the-backlog), each with the button that starts it |
| **Done** | How many tasks got done today and this week |

A card in **Your turn** shows:

- its workflow (a square tag in the workflow's colour, while labels are
  round) and its column (a filled pill),
- how far along it is (a bar with a segment per column, hovering names it),
- how long it has waited,
- the workflow's buttons for you, so you can move it on without opening it.

**Go through them** shows one waiting task at a time, full screen, with
what it asks (such as the plan), its buttons and **Later**. On a phone it
is the quickest way through.

A task whose pull request is open, with nothing for you to press, waits for
the pull request's reviewers. It is never stuck for how long they take.
Their comments, an approval or the merge move it on.

### Filters

| Filter | Narrows to | Remembered |
| --- | --- | --- |
| **All workflows** | One workflow (also as a link: `/board?workflow=…`) | Yes |
| **Person** (where several people sign in) | **My tasks**, someone else's, or nobody's | Yes |
| **Label** | One label | While the tab is open |
| Search | A title, a number, a label or an issue key | While the tab is open |

Filters hold for every view, and stay when you open a task and come back.

### Table

**Table** shows every task as a row: number, title, workflow, column (with
the stage), progress bar, what happens now, labels and the last change.

- Group the rows by whose turn, workflow, column or label, or not at all.
  Grouped by column for one workflow, it is that workflow's pipeline.
- Done tasks stay out until **Show the … done**.
- Ticked rows offer **Start**, **Send to workflow…**, **Labels…**,
  **Move to…** and **Delete**.
- Pointing at a ticket's or pull request's badge (here and on cards) shows
  its title and state. A click opens it there.

The board remembers the view, and where it was scrolled to.

**Moving a task by hand**, to repair something, is on the task's page: its
column pill lists the columns it can go to. The workflow must allow it
(**Tasks can be moved to any column by hand**).

## The backlog

**Backlog** (next to Board, on a phone under **More**) lists every task
waiting in its workflow's first column, across workflows. It is a plugin
that comes with Stithy. An admin can turn it off in **Settings → Plugins**.

- **To sort** holds what was imported since you last looked. **Top** and
  **Bottom** place one, and **Done sorting** clears the box.
- **Your order**: drag a row by its handle to reorder. **Up next** on the
  board shows the top. New tasks go to the end.

Facets narrow it by workflow, source (Jira, GitHub, written here…), age,
label and, where several people sign in, person. Search and ticked rows
work as in the table.

**New task** asks for a title and a description. Labels, workflow and
worktree come after. Unless you open **Worktree and branch**, the task gets
a new worktree on a branch named after it once work starts. Attach files on
the task's page once it exists, or with the board's **New task**.

## The task page

On a narrow screen the timeline and the details become tabs of their own.

**The header** has the task's number and title, its **column pill**, and
the workflow's buttons (Request changes, Accept, Approve plan…).

- The pill names the column, and the [stage](workflows.md) inside it
  ("Pull request · Check commits"). Pressing it lists the stages and the
  columns the task can move to.
- The **…** menu edits the task, switches its workflow, opens a terminal
  and deletes the task.
- On a phone the buttons are a bar at the bottom.

**The timeline** (left) is everything that happened, grouped by column:
sessions, documents (`plan v1`), review rounds, commands and output,
comments, the tracker's comments, notes.

- **Everything**, **Decisions** and **Outputs** filter it.
- Entries with something to show are full rows that open. Small steps
  (moves, edits, automations run on arrival) are grey lines.
- Times are lines under their steps ("↑ 06:42"), at least one per column.

**The middle** has tabs:

| Tab | What |
| --- | --- |
| **Overview** | The task, its attachments for the agents (**+**, drop or paste) and a note |
| **Changes** | The diff with line comments |
| **Outputs** | Saved command output and logs |
| **Assistant** | The [assistant](assistant.md#on-a-task) about this task |
| Documents | Such as the plan. **+** adds one |

Overview starts with who is working on what while agents work. When it is
your turn, it opens with **Your step**: what to read and which buttons
decide. Then comes the plan or the agent's summary, and at **Check
commits** the commits and the pull request's text. When the branch changes
nothing, Overview says so and offers to move the task to the last column.

**Details** (right): links (pull requests, tickets), labels, the worktree
with its folder and branch, the sessions (named by role, such as Builder or
Code reviewer) and the usage.

### Going back to a moment

A timeline entry opens in the middle, with **Earlier** and **Later** to step
through the others.

- Where Stithy kept a snapshot of the code, it shows the files as they were
  then (**Then**), with that moment's comments on their lines. **Since
  then** shows what changed after. **Show the current code** leads back.
- Comment threads show as they stood. Later replies are greyed, and a
  thread says when its code changed later.
- A review round has three tabs: **Review** (the verdict and comments),
  **Code then**, and **Conversation** (the reviewer's conversation up to
  then).

### Changes and line comments

- **Since main** shows everything the branch changes. **Uncommitted** shows
  what isn't committed yet.
- Pick a line number (or drag over several) to comment on lines, or to ask
  an agent about them.
- Comments are drafts until you send them. **Send 2 comments** hands them
  to the agent named beside it (**#1 ▾** picks another). A button that asks
  for text, such as **Request changes**, sends your drafts with it.
- Commented lines have a bar at their left edge, amber while a draft.

How comments follow the code and become threads:
[Code review and pull requests](review.md).

### A terminal of your own

**…** → **Open a terminal** gives you a login shell in the task's worktree,
on your runner. **Terminal in the sandbox** opens one inside the
[sandbox](sandbox.md) when the project allows it. It survives reloads and
restarts, and attaches over SSH too. When it closes, what it showed goes on
the timeline.

## Chats and terminals

A session is a chat by default. Stithy talks to the agent over the Agent
Client Protocol (ACP), or a plugin translates:

| Agent | How Stithy talks to it |
| --- | --- |
| Claude Code | Its stream-json, translated by its plugin |
| pi | Its RPC mode, translated by its plugin |
| Oh My Pi | `omp --mode acp` |
| GitHub Copilot CLI | `copilot --acp` |
| Any other ACP agent | [Added by an admin](#adding-an-agent) |

### In a chat

**The mode chip** below the prompt sets how much the agent may do. Stithy
carries it out by how it answers the agent's requests:

| Mode | The agent… |
| --- | --- |
| **Manual** | asks you about everything |
| **Accept edits** | may edit and read, and asks about the rest |
| **Plan** | may not edit, and uses its own plan mode where it has one |
| **Auto** | may do everything it asks for |

- When the agent asks, a banner shows its own choices (such as **Allow**,
  **Always allow**, **Reject**). **Always allow** on an edit switches to
  Accept edits.
- A question from the agent's question tool (Claude Code's AskUserQuestion)
  shows as a form, and the agent waits. A task's agent asks on its task.
- A read-only library agent can't edit or run commands that change
  anything, whatever the mode.
- Copilot CLI runs its tools without asking Stithy, so the modes can't hold
  it back. Keep its sessions in the sandbox.

The buttons:

| Button | What it does |
| --- | --- |
| **Interrupt** | Ends the agent's turn and keeps the agent |
| **Stop** | Ends the agent (under **…** while it works). Right after, it reads **Undo** |
| **Resume** | Brings a stopped agent back, with its conversation where the agent can |
| **Fork** | Starts a new session with the chat so far |

Beside the mode chip are how full the agent's context is, how much of your
plan's limits is used, and the cost. **ⓘ** explains each. A prompt sent
while the agent starts waits for it. Agents keep working while Stithy
restarts.

### In a terminal

Pick **Runs as: A terminal** in New session or in a profile (Settings →
Agents → Profiles). Claude Code, pi or Oh My Pi then runs in its own
terminal UI, in tmux on the runner.

- The session page has **Terminal** and **Split** beside **Chat**. The chat
  is read from the agent's transcript.
- The prompt box types into the terminal.
- `stithyd attach` opens the same terminal over SSH. The command is on the
  session page.
- Its modes are the harness's own. What it asks on its screen shows in
  Stithy too.

### Adding an agent

An admin adds any other ACP agent under **Settings → Agents → Agents
without a terminal** → **Add an agent**:

| Field | Example |
| --- | --- |
| Name | Gemini CLI |
| Command | `gemini`, on the runner's PATH, or its path |
| Arguments that make it speak ACP, one per line | `--experimental-acp` |
| Files: the folders with its settings and sign-in, which it may write in the sandbox | `~/.gemini` |

It then appears in every agent picker. Its models and thinking levels are
what the agent says it offers.

Its keys never pass through the server. On each runner, its person adds the
command to `harness_programs` and sets the variables under `[env]` in
`runner.toml` ([What a runner allows](runners.md#what-a-runner-allows)). An
agent with running sessions can't be removed.
