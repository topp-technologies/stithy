# Usage and budgets

What agents use, what it costs, and limits that pause them. Both are
plugins that come with Stithy: **Usage** and **Budgets**.

## Usage and cost

After each turn of an agent, Stithy reads what its transcript recorded and
keeps what that turn added, at the column the task was in.

**Where to see it.** The Usage plugin shows:

- the project's **Usage** page (top bar): per day, by column, task, label,
  person and model,
- the task's **Usage** tab: by step and by agent,
- Settings → Usage, across your projects,
- each session's own, next to Context.

`GET /api/projects/{id}/usage?by=place|task|session|person|model|workflow|day`
sums it for plugins and scripts.

**Prices.** pi and Oh My Pi record the cost of each call. Claude Code
records tokens only, which Stithy prices at Anthropic's API prices. So with
a subscription, a cost is what the tokens would have cost. A model without a
known price counts only tokens, and a total that has some shows as "≥ $…".
Set your own prices with [`[[prices]]`](configuration.md#prices). Settings → Agents
→ Prices shows them.

## Budgets

The Budgets plugin's **Budget** section in project settings sets, at API
prices:

- a limit per month for the whole project,
- a limit per task over its whole life,
- on a team, limits per person ([Budgets per person](team.md#budgets-per-person)).

Months are calendar months in the server's time zone (`time_zone`). At 80%
of a limit, and when it is reached, the people concerned are told: the
task's assignee, or else the project's people.

With *Tell me and pause the agents*, reaching a limit also stops the agents:

| Limit | What happens |
| --- | --- |
| A task's | Its agents stop. The task shows *Paused* with **Allow more**, which gives the task a higher limit of its own |
| The month's | Every agent in the project stops, the assistant too. Each paused task says why |

Pausing is a **hold** ([plugins](writing-plugins.md#holds-pausing-agents)). Agents
a hold stopped go on by themselves once nothing holds them: the task gets
more, a limit is raised, the month turns, or the plugin is turned off. The
assistant isn't resumed. It starts again with its next prompt.
