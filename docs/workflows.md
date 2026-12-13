# Workflows

A **task** is a card on the board. The project's **workflow** says which
columns (**states**) there are, and what happens when a task arrives in one
or someone presses a button: start an agent, run a command, move the task
on. With **Plan → Build → Review**, for example:

    Backlog → Planning → Plan review → Building → Code review → Done
              an agent   you approve    an agent    you accept
              plans      or send back   builds      or send back

This page is about making a workflow. Every node of the canvas is in
[Workflow nodes](workflow-nodes.md).

## Your own workflow in a minute

1. On the project's Workflow page, press **New workflow**.
2. Give it a name, tick the [blocks](#blocks) you want (Plan, Your review,
   AI review, Pull request) and pick the agent that does the work.
3. On the board, press **New task**, then the button under Up next ("Start
   planning").

From then on, when it is your turn, the task's card under **Your turn** has
the buttons that move it on.

New projects use **Simple kanban**: four columns, and nothing runs by
itself. Starting a session on a Backlog task offers to move it to In
progress too.

**Several workflows.** A project can have several. One is the default
(Workflow page → its tab → **…** → **Make the default**).

- **New task** asks which one.
- The board shows all of them (**All workflows** narrows it to one).
- A task's menu has **Switch workflow…**.
- Imported issues can go to one by their labels or type
  ([Connections](connections.md)).

**Where the work is set up.** In a workflow built from blocks, a button only
moves the task. The work happens in the column it moves to, as a step that
starts when the task arrives ("Arrives from Plan review"). The button's text,
such as your feedback, is passed on. So what happens in a column is found in
that column.

**Stages.** A **stage** is a step inside one column. "Pull request" has the
stages *Committing*, *Check commits*, *Open* and *Comments*.

- A card names its column's stage. One that waits for you says "Your turn:
  …" with its buttons.
- On the task page, the column pill names the stage ("Pull request · Check
  commits") and lists the stages in order.
- A task entering a column starts in its first stage.

So a step that needs you doesn't need a column of its own. On the canvas,
any trigger can be limited to stages, and **Set the stage** moves a task to
another ([Nodes](workflow-nodes.md)).

## The ready-made workflows

### Plan → Build → Review

The blocks Plan and Your review, which the tutorial uses:

| In state | When | Then |
| --- | --- | --- |
| Backlog | "Start planning" (with optional instructions) | Move to Planning |
| Planning | Arrives from Backlog | Create the task's worktree, start an agent with the planning prompt |
| Planning | Arrives from Plan review | Send the feedback |
| Planning | The agent finishes its turn | Save its answer as `plan` (unless it saved one), move to Plan review |
| Plan review | "Request changes" (feedback) or "Approve plan" | Move to Planning or Building |
| Building | Arrives from Plan review | Switch the planner to Auto and send "implement this plan". If it is gone, start a builder with the plan |
| Building | Arrives from Code review | Send the feedback (to a new builder if none runs) |
| Building | The agent finishes its turn | Save its answer as `summary`, move to Code review |
| Code review | "Request changes" (feedback) or "Accept" | Move to Building or Done |
| Done | Arrives from anywhere | Stop the task's sessions |

### Build ⇄ Review

The AI review block. A builder agent and a reviewer go back and forth before
a person looks at the work. Four columns: Backlog, Building, Review (stages
*AI review* and *Your review*) and Done.

| In | When | Then |
| --- | --- | --- |
| Backlog | "Start" | Move to Building |
| Building | Arrives from Backlog | Create the worktree, start the **builder** in Auto mode |
| Building | The builder finishes its turn | Save its answer as `summary`, move to Review |
| Review · AI review | Arrives from Building | Start a **reviewer** as `code-reviewer`, or send the running one a follow-up |
| Review · AI review | The reviewer presses "Request changes" | Record the round, move to Building. At the round limit (3), go to Your review instead |
| Review · AI review | The reviewer presses "Approve" | Record the round, go to Your review (refused while one of its threads is open) |
| Review · AI review | The reviewer finishes without deciding | Remind it once |
| Building | Arrives from Review · AI review | Send the review and its line comments to the builder |
| Review · Your review | Arrives | Stop the reviewer |
| Review · Your review | "Request changes" or "Accept" | Move to Building with the feedback, or to Done |

How the review loop works:

- The reviewer is the agent `code-reviewer`. Saving the workflow adds an
  example one to the project's agents (Settings → Agents) if there is none
  of that name. Change it there, or write your own first.
- The reviewer stays for all rounds of one review, so it remembers what it
  asked for. Each follow-up tells it what the builder answered on each
  comment, and whether those lines changed.
- Each line comment is a [thread](review.md#review-threads). The builder
  answers, the reviewer resolves it. The reviewer can approve only when all
  its threads are resolved.
- The review ends with an approval or at the round limit, and the reviewer
  stops. After your "Request changes", the next review gets a fresh
  reviewer. The builder keeps its session.
- The task page lists the **review rounds**: each verdict, the reviewer's
  line comments with the code, and the builder's summary. The board card
  shows "Review 2/3" until the review ends.

### Build ⇄ Review → Pull request

The Pull request block goes on from Build ⇄ Review. The accepted work
becomes a pull request, and reviewers' comments on it come back through the
same loop. See [Pull requests](review.md#pull-requests).

### Helpers

An agent can hand work to helpers. `spawn_session` starts one (at most three
at a time). With `worktree: "new"` the helper works on its own branch off
the agent's, which the agent merges when the helper is done. A library
agent with [sub-agents](library.md#make-an-agent) also has `run_subagent`,
which starts one and waits for its answer.

## Blocks

A workflow is put together from **blocks**:

| Block | What it adds |
| --- | --- |
| **Plan** | An agent plans the task, and you approve the plan before anything is built |
| **Your review** | You look at what the agent built, and accept it or ask for changes |
| **AI review** | A reviewer agent sends the work back until it approves. Then you review |
| **Pull request** | Accepted work is committed, pushed and opened as a pull request. Done on merge |

**New workflow** asks for a name, the blocks and the harness for the agents.

- No block gives the simple kanban, where nothing runs by itself. With a
  block, a builder agent does the work.
- AI review and Pull request bring Your review with them.
- All four give "Plan → Build ⇄ Review → Pull request".
- Left empty, the name is made from the blocks.
- The dialog can also start from **a copy** of the workflow you're looking
  at, or from one in your [library](#the-library).

The result is an ordinary workflow. Change it on the Workflow page.

### Adding a block

**Add block** puts a block into the workflow you have, a built-in one or one
from your [library](#the-library):

| Block | Goes |
| --- | --- |
| **Plan** | After a column (usually Backlog). Planning and Plan review come in between. What the next column started now starts after the plan is approved, with the plan |
| **Your review** | After the column that builds |
| **AI review** | *Into* a review column, as its first stage |
| **Pull request** | After the last review. A merge moves the task on (usually to Done) |

If a column name is taken already ("Code review" twice), Add block asks for
new names first.

A block wires itself in. Say you add Your review between Building and Done:

- Building now moves on to the review, and the review to Done.
- **Request changes goes back to** the column that builds. By default that
  is where the column before already sent work back, else the nearest
  column that starts an agent. What the builder gets there is added to that
  column.
- The block's agents run in the harness the workflow already uses.

**Check marks.** What a block can't wire with confidence is marked
**check** on its node or column, and listed above **Save**. For example: a
column nothing moves on from, feedback going back to a column where no agent
works, a builder that doesn't save its `summary`. Clicking an entry selects
its node, and changing it clears the mark.

**Fix with the assistant** sends the list and the unsaved workflow to the
assistant, which proposes a fixed workflow. Applying it replaces your
draft. The assistant also has the blocks as tools, so "planning, an AI
review and a pull request at the end" works in its chat.

### Removing a block

Delete its columns (**Delete state** in a lane's settings). What led into a
column then leads on to where it led. The settings list what changes before
anything does.

A column of a block also offers **Delete the block**, which removes all its
columns and what it added to other columns. An AI review has no column of
its own: it goes with its review column, or by hand on the canvas. Tasks in
a deleted column go to the first column when you save.

### Skipping a step

Not every task needs every step: a bug needs no plan, a typo no AI review.
A step can be skipped for some tasks, in two ways.

**A skip button**, where a person moves tasks into a block:

1. On the Workflow page, open the settings of the block's first column.
2. Press **Add a skip button around** and give it a caption ("Skip
   planning").
3. The column before gets a second button. It takes the task to where the
   work would go without the block. With Plan, the builder then starts
   without a plan.

A block that tasks enter by themselves (Your review after the builder, an AI
review) has no button to skip, and the editor says so.

**A decision**, where the task moves on by itself. Put a **Decide with an
agent** or **Decide with a script** step where the chain moves the task on,
and give each way its own steps. In Build ⇄ Review, Building's "Built" chain
can decide before the review:

    Built → Save the summary → Decide: review          → Move to Review
                                       skip_review     → Move to Review · Your review

The agent looks at the changes and picks a way. The timeline says which and
why. Without a model, a script decides instead. The default one skips the
review under 20 changed lines.

## The workflow page

The Workflow page is the [canvas](#the-canvas). Each state (a column) is a
lane, in the order tasks go through them.

**A lane's settings.** Select a lane's title. Its settings open on the right
(at the bottom on a phone):

- **Name**, **Earlier** and **Later** (the order of states), **Start new
  tasks here**, its stages, and **Delete state**.
- **What happens here**, in words: the blocks it belongs to, the agents that
  start there and when, the buttons and where each leads, and what its
  chains decide. Each opens its step's settings.
- **Add a skip button around** a block that starts there.
- A column nothing leads into says so, and offers to make a button lead
  there.

**The toolbar** has:

- the workflow's name, **Add column**, **Add block**, the library,
  **Undo** and **Redo**,
- on a wide screen, **Arrange automatically** and **Tidy up** (a phone
  always arranges it),
- plugins' panels, such as [Workflow health](#the-workflow-learns)'s
  **Health**,
- the **…** menu: **Edit as JSON**, **Tasks can be moved to any column by
  hand**, and with several workflows **Make the default** and **Delete
  workflow…**.

**New workflow** is at the top right. With several workflows, tabs above
the toolbar switch between them. On a phone the toolbar is one row of
icons.

Nothing changes until you press **Save**. What keeps it from saving is
listed above it, and a line about a node opens that node.

### The library

Your library holds your own **workflows** and **blocks**, for any of your
projects. **New workflow → Start from** offers its workflows, and **Add
block** its blocks. They are yours alone.

**Save to library** in the workflow editor keeps:

- **This workflow**: the whole workflow. A name you have already asks
  first.
- **Some columns**, as a block, such as a review with your checklist. What
  the columns point to outside becomes "the column before", "the column
  after" and "where Request changes goes back to", so the block fits any
  workflow. What stays behind is listed before you save.

The [marketplace](plugins.md#the-marketplace)'s **Workflows** and
**Blocks** keep the library:

- **Your library** at the top, to rename and remove entries.
- **Export** downloads an entry as a `.stithy.json` file. **Import a file**
  adds one. A broken file, or one from a newer Stithy, is refused.
- Below are the catalogs' workflows and blocks. **Add to my library** adds
  one, with the plugins its steps need.

Built-in blocks work like your own, so both kinds are added, marked and
removed alike.

### Sharing, versions and updates

Where several people sign in, the library can be shared:

- Save to library asks whether to keep an entry for **Only you** or
  **Shared**. **Share…** shares one of yours.
- **Shared with you** in the marketplace lists what others shared. Start
  from and Add block offer them too.
- **Shared with** says who sees an entry: everyone, a **group** (Settings →
  Users → Groups, you share with groups you're in), or one project's
  members.
- Anyone may use what they see. Its author, or an admin, renames it,
  publishes a new version or removes it.
- Sharing isn't taken back. Remove the entry, or export it and import it
  into your library.

**Versions.** Save or import as "Version 2 of …" to publish a shared
entry's next version. The older ones are kept.

**Updates.** A workflow remembers the library entries it was made from.
When one has a newer version, the editor says so ("changed (v1 → v2): 2
steps changed").

- **Update** merges it into your draft. What only the new version changed
  is taken, what only you changed stays. Where both changed the same node,
  yours stays and is marked to check.
- **Not now** hides it until you open the page again.

## The canvas

The canvas shows everything the workflow does. Each state is a lane. Inside
a lane, **nodes** connected by arrows form chains.

- A chain starts with a **trigger** and runs the nodes after it in order,
  when the trigger fires for a task in that lane.
- A step has a handle for each way it can end: **Then**, **If it fails**
  (red), or an **If**'s **Yes** (green) and **No**. The arrow goes on only
  when the step ended that way. A failure that leads nowhere stops the
  chain.
- A lane named "Any state" holds chains for every state.
- Buttons show where they lead ("→ Building"). Selecting a button or a move
  lights up the state it goes to.
- A **Start an agent** step goes on by Then once the agent's turn ends,
  with its answer as `{{output}}` ("Go on when its turn ends"). Turned off,
  Then goes on as soon as it starts.
- Dashed lines join a step that starts an agent to what reacts to that
  agent (its "agent finished / waiting / exited" triggers). They are drawn
  for you.
- A state with **stages** shows them in its title row, and its lane is
  split into bands, one per stage, in the stage's colour. Clicking a stage
  dims what doesn't run in it.

Automations use the same editor ([Automations](automations.md)).

### Editing a flow

The workflow canvas and the
[automation](automations.md#building-an-automation) editor work the same
way:

| To | Do |
| --- | --- |
| Add a step | Press "+" at a free circle, or above a connection to insert one |
| Connect two steps | Drag from a circle to a step |
| Add a lane or trigger | **Add column**, or a lane's "Add trigger" |
| Edit a node | Select it. The inspector opens on the right |
| Remove | Select it and press Delete or Backspace |
| Undo or redo | **Undo** and **Redo**, or Ctrl+Z (⌘Z) and Ctrl+Shift+Z or Ctrl+Y (⌘⇧Z) |

**The inspector** shows the selected node:

- **Type**: another kind of the same group. Its connections stay where the
  new kind has the same outcome.
- **Name**, shown on the node and in the task's activity.
- Its own fields.
- **Goes on to**: what each outcome leads to. **Add** (or **Add alongside**,
  to run several side by side) adds a step.
- A button's inspector has **Moves the task to**.

Undo takes back any change, even **Discard**, and keeps working after
saving. So deleting doesn't ask first.

**Arrange automatically** (on at first) lays out the nodes, one row per
chain. Turned off, nodes stay where you put them, and **Tidy up** arranges
them once.

## The workflow learns

**Workflow health** is a plugin that comes with Stithy. It notes where tasks
are held up, without an agent and without tokens. When you ask, an agent
reviews a workflow from those notes and proposes changes. A team can
install its own plugin that counts differently, from the same
[events](writing-plugins.md#events).

### Friction

Each kind of friction counts with a weight:

| Kind | Weight | When |
| --- | --- | --- |
| Review hit its round limit | 3 | A review loop ran out of rounds |
| Sent back by a person | 2 | A person sent the task to an earlier column or stage |
| A step failed | 2 | A workflow step failed |
| An agent crashed | 2 | One of the task's agents exited with an error |
| The user complained | 2 | The task's assistant noted it |
| An agent got stuck | 1 | An agent showed no progress for a while |
| Moved by hand | 1 | A person moved the task forward past the buttons |
| Change asked for in the chat | 1 | The task's assistant passed on a change you asked for |
| Commands run by hand | 1 | A person closed a terminal on the task |
| A gate refused a move | 1 | A state's [gates](workflow-nodes.md#gates) kept the task out |

It also notes when tasks enter and leave each column, so it knows how long
tasks usually stay where. Everything is kept per workflow.

### Health

The editor's **Health** button opens a panel beside the canvas, over 7, 30
or 90 days:

- the columns that held tasks up, the worst first, with what happened, how
  long tasks usually stay, and what agents used there,
- **Every entry**, one by one.

The plugin's page (Settings → Workflow health) shows the same across all
your projects.

### A review

**Review this workflow** in Health starts an agent of the plugin, as you
(it counts toward your budget). An [automation](automations.md) can run it
too, with the **Review a workflow** step.

The agent gets a digest: the workflow, the friction, where time and tokens
went, and the workflow's JSON. It proposes at most three focused changes, or
says nothing needs changing.

**The proposal** waits in the workflow's editor, on the board and on the
assistant page. It lists each change with its reasons and tasks.

- **Apply** saves it. **Discard** drops it.
- **Reply** sends your words to the agent, which revises it.
- One proposal waits at a time. A new one replaces it.

## Whose account a command runs as

A workflow's own commands (**Run a command**, and **Open a pull request**'s
`command`) run on the default [runner](runners.md) of the person who
wrote them, as them.

- Saving a workflow makes its new and changed commands yours. A command
  saved unchanged stays its writer's. Applying the assistant's proposal
  counts as writing what it adds.
- Who presses the button, or whose task it is, doesn't matter. Nobody's
  command runs on somebody else's machine.
- A command nobody has saved yet, or whose writer was removed or has no
  runner, doesn't run until someone saves the workflow with it.
- `commands = false` in a runner's `runner.toml` turns them off on that
  machine.
