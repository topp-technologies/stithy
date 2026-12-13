# Working as a team

What Stithy shows once a second person signs in. On a server of one person,
none of it is in the way. How each person's agents run on a machine of
theirs is in [Runners](runners.md).

## People

Settings → Users:

- Everyone has their own sign-in, with a username and a password. Single
  sign-on is not there yet.
- An admin adds a teammate with a first password, which they change under
  Account. Admins reset passwords and disable accounts there.
- Admins always see Settings → Users, so they can add the first teammate.
  The rest of this page appears once a second person can sign in.

**Each person's agents** run on a runner of theirs (Settings → Account →
Runners), with their own agent subscription, git identity and files. Without
one, a person's agents don't run, admins' too. The Users page says where
each person's agents run.

**Groups** (on the same page) put people together, such as "Backend" or
"Design", so the team library can share with them alone.

**Service accounts** never sign in. Automations run as them instead of as a
person. An admin connects a runner for one from its menu (**Connect a
machine**).

## Members of a project

Project settings → Members. Choose a teammate and a role, and press **Add**.

| Role | May |
| --- | --- |
| Member | See the board, start agents and review |
| Owner | Also change the project's workflow and settings |

Line comments on a task's changes are drafts until their author sends them.
Until then only the author sees them, as on a forge.

## Who did what

Each person shows by their picture (Account → Add a picture), else their
initials. Hovering it gives their name and username. A task's timeline, the
Agents list and an agent's page show who started each agent. An agent an
automation started names the automation and the person it runs for.

## Assigning tasks

Tasks get an assignee, set on the task's page and shown on its card. What
waits on a task (an agent's question, a review) goes to its assignee alone.
**Person** on the board and in the backlog narrows them to yours (**My
tasks**), someone else's or nobody's.

## Escalation

Project settings → Escalation. When something still waits after the time
set there (an agent's question, a task at a person's step, a workflow
proposal, an automation's approval):

- the project's owners are told once,
- those it waits for are reminded,

under the bell, and by push or email as each person chose under Settings →
Notifications.

## Budgets per person

The Budgets plugin also has limits per person:

| Limit | Set by | Where |
| --- | --- | --- |
| Per month in one project | The project's owners | Project settings → Budgets per person |
| Per month across all projects | Admins | The **Budgets** page in the menu, where everyone sees their own |

The person, and whoever manages the limit, are told at 80% and at the
limit. With *pause*, the person's agents stop at the limit until it allows
them again. A project's own limits are on the
[Usage and budgets](usage.md#budgets) page.

## The team library

Workflows and blocks can be shared with everyone on the server, a group, or
a project's members ([Sharing, versions and updates](workflows.md#sharing-versions-and-updates)).
The marketplace's **Workflows** and **Blocks** list them under **Shared
with you**.

- Share a workflow, and your team starts new projects from it.
- When you publish a new version, projects using it get an update to merge,
  keeping their own changes.

Plugins share their things there too: automations
([In the team library](automations.md#in-the-team-library)), and any
plugin whose items a catalog can carry.

## Automations

[Automations](automations.md) start work by themselves: on a schedule, on a
new issue or comment, on a push, or when another tool calls a webhook. On a
team, an automation can also:

- run as a teammate or a service account,
- ask before each run,
- keep to a monthly budget,
- be shared in the team library.

See [Options](automations.md#options).
