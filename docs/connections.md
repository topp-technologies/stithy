# Connections

A project's connections are the trackers and forges it works with. Issues
become tasks and stay in sync, and pull requests are opened there.

| Tracker | Imports issues | Pull requests |
| --- | --- | --- |
| GitHub (also Enterprise Server) | Yes | Yes |
| GitLab | Yes | Yes |
| Jira Cloud | Yes | No |
| Jira Server and Data Center | Yes | No |
| Bitbucket Data Center | No | Yes |

Stithy reaches each tracker through a tracker [plugin](plugins.md) that
comes with it (the marketplace's Trackers). While a tracker's plugin is off,
its connections wait. They are kept but not synced, and new ones can't be
added.

## Adding a connection

Project settings → Connections → **Add a connection**:

1. Pick the tracker, and give the connection a name and an address. For
   github.com and gitlab.com, keep the default.
2. Say what to import:
   - GitHub and GitLab: the **Repository** (`owner/name`), and optionally an
     assignee, labels and a state.
   - Jira: a **JQL** query, such as
     `project = ENG AND assignee = currentUser()`.
3. Enter a **Token** (see below).
4. Choose where new tasks start (**New tasks start in**), how often to sync
   (**Sync**: from every few minutes to once a day, or only with **Sync
   now**), and labels to add to every imported task.
5. Press **Test connection**, then **Connect**. The first sync runs at once.

| Tracker | Token |
| --- | --- |
| GitHub | A fine-grained token with read access to issues, and read and write access to pull requests |
| GitLab | A personal access token with `api` (`read_api` only reads) |
| Jira Cloud | An API token from id.atlassian.com, with your email |
| Jira Server and Data Center | A personal access token |
| Bitbucket Data Center | An HTTP access token or personal access token, with write access to the repository |

## What a sync does

Each sync brings new issues as tasks, and updates the ones it brought
before.

- Title, description and labels follow the tracker until you edit them in
  Stithy. Then your edit wins.
- If a field you edited also changes upstream, the task notes it and waits
  for **Take theirs** or **Keep mine**.
- The card's badge shows the issue's status.
- A sync never moves a task. A workflow can, with the **Issue closed
  upstream** trigger. **Set the ticket's status** goes the other way.
- A task you delete stays deleted.
- An issue that two connections of a project would import stays with the
  first.
- The issue's comments show on the task's timeline and to its agents. The
  **New comment upstream** trigger hands new ones to the workflow.
- Labels and Jira issue types can be renamed per connection
  (`Story` → `type::story`) or left out. Jira's wiki markup arrives as
  Markdown.

**Several workflows.** **Workflow for imported tasks** sends issues to one
by label, or for Jira by issue type.

**People.** Once a sync has seen the tracker's people, **People** on the
connection says who each one is in Stithy. Tasks follow the tracker's
assignee.

The connection's line says what the last sync found ("Up to date · 1 new 2
min ago").

## How a connection fares

The dot before a connection's name says how it fares:

| Dot | Meaning |
| --- | --- |
| **Healthy** | Its last sync worked |
| **Failing** | Its syncs failed, with how many in a row. The line below says since when, and the tracker's answer |
| **Waits** | Its tracker plugin isn't installed or is off |
| **Paused** | **Enabled** is off in the connection's settings |
| **Never synced** | No sync has run yet |

When a connection has failed for an hour, the admins are told ("A
connection keeps failing" in Settings → Notifications). The tracker's card
in the marketplace's Installed says how many of its connections fail.

## Changes at once

Without a webhook, a connection syncs on its schedule. With one, the
tracker tells Stithy at once when something changes. Stithy then syncs and
looks at the pull requests of tasks that wait for them.

Edit the connection: **Changes at once** shows the address and its secret
to add in the tracker:

| Tracker | Where | Events |
| --- | --- | --- |
| GitHub | The repository's Settings → Webhooks → Add webhook. Content type `application/json`, the secret | Issues, Issue comments, Pull requests, Pull request reviews, Check suites |
| GitLab | The project's Settings → Webhooks. The secret as its Secret token | Issues, Comments, Merge requests, Pipelines |
| Jira Cloud | Settings → System → WebHooks → Create a WebHook. The secret as its Secret | The issue and comment events |

- A delivery counts only with the connection's secret. Others are refused.
- The connection's line shows the last delivery ("Webhook: last delivery 1
  min ago · pull_request_review (approved) on #212").
- The address must be reachable from the tracker. For a server behind a
  firewall, use the schedule.
- After `stithyd secret-key rotate`, each tracker needs the new secret.
