# Automations

Work that starts by itself, on a schedule or when something happens, rather
than when someone moves a task.

A project's **Automations** page holds work that isn't tied to one task in a
column. Automations is a plugin that comes with Stithy, built on the same
[plugin API](plugins.md) as anyone's. For a task's own branch or CI, use the
workflow's **Branch activity** trigger instead
([Workflow nodes](workflow-nodes.md#branch-activity)).

## Examples

### A nightly review

1. Automations → **New automation**. Name it "Nightly review".
2. **Add a trigger** → **On a schedule**. Set **Runs** to Weekdays and
   **At** to 07:00.
3. **Add a step** → **Start an agent**. Pick a **Library agent** such as the
   example Code reviewer ([Agents](library.md)), which is read-only and so
   never stops to ask. Give it a **Prompt**: "Review the commits since
   yesterday and list what looks wrong."
4. Press **Create**. The first time, Stithy asks **Let Automations act as
   you?** ([Whom a run acts as](#whom-a-run-acts-as)). Press **Let it**.
5. Press **Run now** to try it.

The run shows on the card. Its agent shows on the Agents page as "started by
automation “Nightly review”".

An agent that may change files can stop at a permission prompt. The run
then says **Needs you** until someone answers. For unattended runs, pick a
read-only agent or a mode that doesn't ask.

### A webhook to triage

When CI is red, an agent looks into it, and a task with its findings waits
for someone.

1. **New automation**, named "CI triage". **Add a trigger** → **A
   webhook**.
2. **Add a step** → **Start an agent**, with the **Prompt** "CI failed with
   this output. Find out why and say what to do: {{input}}".
3. Under **Goes on to**, **Then** → **Add** → **Create a task**. Give it the
   **Title** "CI red: {{date}}", the **Description** `{{output}}` (the
   agent's last answer) and the **Column** it should wait in.
4. In case the agent fails: on the agent, **If it fails** → **Add** →
   **Create a task** "Triage failed, look yourself", with `{{input}}` as its
   description.
5. Press **Create**. The webhook's address is shown once. Give it to the CI's
   failure hook:

   ```sh
   curl -X POST --data-binary @ci.log https://stithy.example.com/api/plugins/automations/hooks/run/<token>
   ```

### With the assistant

**Ask the assistant**, under the page's intro, opens the project's
assistant. Describe what should happen ("a task with release notes for each
new tag") and it proposes an automation, or a change to one. The proposal
waits as a card:

- **Open in the editor** shows it on the canvas, not saved yet. Change what
  you like, then **Create** or **Save**.
- **Reply** sends your answer to the assistant, which revises it.
- **Discard** drops it.

Nothing runs until you save it.

## Building an automation

An automation is a flow on a canvas, like a workflow: triggers on the left,
wired to steps. Editing works as in the workflow editor
([Editing a flow](workflows.md#editing-a-flow)). On a phone, nodes stand one
per row, and their settings open below the canvas.

Each step ends one of two ways, each a handle of its own:

| Way | When |
| --- | --- |
| **Then** | It did what it should: a command exited with 0, an agent finished its turn, a task was created |
| **If it fails** | A command exited otherwise or ran out of time. An agent said it couldn't do it, exited early, or a budget stopped it |

An **If** step ends **Yes** or **No** instead. It tests a text
(`{{output}}` by default): it **contains** a word, **matches** a regular
expression, or **is empty** (in any case). It passes on what it got.

- A failure with nothing wired fails the run and tells people. A run whose
  failures all lead somewhere ends **Done**.
- Several connections from one handle start their steps side by side.
- A connection may lead back (tests → fix → tests again). A step runs at most
  5 times in one run.
- A step no trigger leads to is marked **not connected**, and the editor
  doesn't save.
- An automation may have several triggers, but at most one webhook. **Run
  now** asks which trigger to run as.

### Triggers

| Trigger | When |
| --- | --- |
| **On a schedule** | At the times you set: every few minutes or hours, daily, weekdays, weekly, or a cron (`0 9 * * 1-5`). The editor shows the next three runs |
| **An issue on the tracker** | A sync saw a new issue, a closed one, or a new comment |
| **A push to a branch** | The branch on `origin` (or another remote) has a new head commit. The commit is the input |
| **A tag pushed** | New tags whose name matches the pattern (`v*`, `release-*`). The input is "name commit" per tag |
| **CI on a branch** | **CI goes red** when a new commit's checks fail, **back to green** when they pass again. The input lists the failed checks |
| **A webhook** | Something calls its address with `POST`. The body is the input |
| **By hand** | Only **Run now** starts it. With **Ask for** set, it asks for a text first, which is the input |
| **Another automation finished** | Another automation of the project ended a run, done or failed. The input is what it passed on, or why it failed |

More on the triggers:

- **Issues** can be narrowed to one connection, and by the task's labels
  (`*` matches any text, as in `area/*`), labels it must not have, a title
  or description matching a regular expression, and its assignee.
- **Pushes and tags** are seen with `git ls-remote` on the server, every
  `timer_secs`. A release on GitHub or GitLab comes with its tag.
- **CI** is asked every two minutes, from the project's forge connection.
  The branch is the default one unless you name another.
- The first look of a push, tag or CI trigger only notes how things stand.
- An automation that would start itself again, directly or through others,
  is refused on saving.

### Steps

| Step | What it does |
| --- | --- |
| **Create a task** | With a title, description and labels, in a workflow's column, whose "task entered" steps then run. Passes on its title |
| **Start an agent** | A session in the project's checkout, not on a task. Done when its turn ends. Passes on its last answer |
| **Run a command** | `sh -c` in the project's checkout, on the runner of whoever last wrote the command ([Whose account a command runs as](workflows.md#whose-account-a-command-runs-as)) |
| **If** | Goes on by Yes or No, see above |
| **Ask the board assistant** | Sends the prompt to the assistant on the board. Fails while it is busy |
| **Review a workflow** | From [Workflow health](workflows.md#the-workflow-learns). Its agent reviews a workflow, and its proposal waits in the editor |

**Run a command** gets on stdin what the step before passed on (else the
input). It gets the same variables as a
[workflow's command](workflow-nodes.md#run-a-command), plus
`$STITHY_AUTOMATION` with the automation's name. It passes on what it writes
to `$STITHY_OUTPUT`, else its output.

### Placeholders

Titles, descriptions, prompts and an If's text can use:

| Placeholder | What |
| --- | --- |
| `{{input}}` | What started the run: Run now's text, a webhook's body, the issue and its comment, a commit, the tags, the failed checks, what another automation passed on |
| `{{output}}` | What the step before passed on |
| `{{now}}`, `{{date}}` | In the server's time zone |
| `{{project.name}}`, `{{automation.name}}` | |
| `{{task.title}}`, `{{task.number}}`, `{{task.description}}`, `{{task.slug}}`, `{{task.state}}`, `{{task.stage}}` | The issue's task, or the task an earlier step created |

A task titled "Triage {{date}}" becomes "Triage 2026-11-17".

## Runs

Each automation's card shows what triggers it, when it runs next, what it
does with placeholders filled in, and its runs. Each run shows what started
it, what came in, how each step went, and the task, agent or output it
made. Agents and tasks it made name it as their starter.

- **Run now** starts one by hand. For a webhook or issue trigger, it asks
  for an optional sample input first.
- **Pause** stops it from starting until you resume it.
- A run whose agent waits for an answer says **Needs you**, with a link to
  the agent.

**Guard rails:**

- A run never overlaps the one before. A trigger during a run is kept as
  **Skipped**.
- Schedule times missed while the server was down run once.
- A failed run tells the project's people ("A plugin asks you" in the
  notification settings).
- After a restart, a running command step is marked failed, and a running
  agent step is picked up again.

**Automation runs**, in the account menu (on a phone under **More**), lists
the newest runs in every project you see.

## Whom a run acts as

An automation runs as its author (an agent started by Run now runs as whoever
pressed it). A command runs as whoever last wrote it. On a server of one
person, that is you. On a team, the project's owners, admins and the author
may change, run or delete it. The project's members see it.

A run started by a schedule, a webhook, an issue or another automation has
nobody looking. Automations then acts as its author, which each person
allows once (**Let Automations act as you?**). Settings → Account → Plugins
acting as you shows it and takes it back. Taken back, their automations'
runs fail until they allow it again.

## Webhooks

A webhook automation gets its own address, shown once when you save it:

```sh
curl -X POST --data 'main is red' https://stithy.example.com/api/plugins/automations/hooks/run/<token>
```

- The token is the secret. Anyone with the address can start the run, so
  keep it like a password. Only its hash is stored.
- If it leaked, select the webhook trigger and press **Make a new address**.
  The old one stops working.
- Bodies are at most 64 KB. An unknown or paused automation answers 404.
- Whatever calls it must reach the server, through the
  [reverse proxy](configuration.md#reverse-proxy) for something outside.

## Options

Where several people sign in, an automation's editor has **Options**:

| Option | What it does |
| --- | --- |
| **Runs as** | Whose runner its agents and commands run on. Anyone may pick themselves. Owners and admins may pick one of the project's people or a service account. Once it runs as someone else, only an owner or admin changes it |
| **Ask before each run** | A run waits as **Waits for approval** until an owner, an admin or the author presses **Approve** or **Decline**. Declined after a day. Run now doesn't ask |
| **Monthly budget** | What its agents may spend per month, at API prices (with the Budgets plugin). At 80% its people are told. At the limit, new runs are skipped and running agents stop |

**Service accounts** are users that never sign in. An admin adds one under
Settings → Users → Add user → "A service account", and connects a runner
for it there (**Connect a machine**). They have no password, can't be admins
and aren't offered as assignees. Add one as a member to the projects whose
automations should run as it.

## In the team library

**Team library: save it there**, on a card, keeps an automation's triggers
and steps for everyone on the server. Saved again under the same name, it
becomes the next version. What belongs to one project stays behind: the
connection, the column, whom it runs as, the webhook's address and so on.

**Team library**, at the top of the page, lists the library's automations.
**Add** puts one in the project, paused and as yours. Set what was left
behind, then resume it.

## Settings

In the server's config file:

| Setting | Default | What |
| --- | --- | --- |
| `time_zone` | The system's | The IANA time zone schedules run in, e.g. `Europe/Berlin` |
| `timer_secs` | 30 | How often schedules, pushes and waits are checked |

Inside a workflow, the **Waiting longer than** trigger reacts to time, for
example to remind an agent or move a stale task back
([Workflow nodes](workflow-nodes.md#triggers)).
