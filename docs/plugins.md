# Plugins

> **Preview.** Plugins are new. Until 1.0, the plugin interface (the
> package format, the WIT worlds, the API, what a plugin may ask for) can
> change with each minor version, and plugins are built again for it (see
> [Versions and the plugin interface](writing-plugins.md#versions-and-the-plugin-interface)).

A plugin is WebAssembly that runs in a sandbox of its own inside the
server. It can't read your files, run programs or reach the network, except
for what an admin allows it.

| Kind | What it does | Examples |
| --- | --- | --- |
| **Harness** | Runs a coding agent: starts its program, follows its turns, reads its conversation | Claude Code, pi, Oh My Pi, GitHub Copilot CLI, the demo agents |
| **Tracker** | Talks to an issue tracker or forge: imports issues, opens pull requests, follows what is said on them | GitHub, GitLab, Jira Cloud, Jira Server and Data Center (with Confluence, for knowledge), Bitbucket Data Center |
| **Notification channel** | Sends what Stithy tells people somewhere besides push and email, such as a chat | |
| **Tools** | Gives coding agents tools beside [Stithy's own](assistant.md#agent-tools-the-stithy-mcp-server), whatever harness they run on | |
| **Steps and gates** | Adds kinds of node to workflows and automations. A **step** is something a chain does. A **gate** is a test before a task enters a state | Workflow health's "Review a workflow" |
| **Views** | Adds a web page: a board view, a task tab, or a page in the project. Needs no WebAssembly | Whose turn, Table, Backlog |
| **Long-lived plugin** (an *app*) | A whole system: tools, steps, gates and views at once, plus tables in the database, events, timers, webhooks, and acting as people who let it | Knowledge, Automations, Budgets |

An agent that speaks ACP needs no harness plugin (Settings → Agents). Where
Stithy makes an agent without a harness named (the assistant, a workflow
from blocks, the code reviewer), it uses the first harness that runs here:
Claude Code, then pi, then Oh My Pi, never the demo agent. The server's
`default_harness` setting (such as `pi`) picks another.

## The marketplace

Plugins are added and kept in the **marketplace** (the shop icon in the top
bar, on a phone Settings → **Marketplace**). Everyone can look. Admins
manage plugins, and on a team also the [plugin managers](#plugin-managers)
they name.

- It sorts what the catalogs offer by category (coding agents, trackers,
  workflows & automations, board & tasks, knowledge & tools, costs &
  insight, notifications, other), with a search.
- Each card says what the plugin adds and where it shows ("A page:
  Knowledge · A part of tasks' details · 4 tools for agents").
- **Installed** lists what this server has, and what is wrong with each
  (stopped, its program missing, connections failing).
- **Updates** lists what waits.

**A plugin's page.** Before installing, it says what the plugin brings and
may do, and its versions. **Install** asks what it may do (untick what it
shouldn't), then **Install and allow**. Once installed, the page has:

- its state, with **Turn off** and **Turn on**,
- what it adds, with its own settings pages,
- what it may do, with **Change…**,
- the projects it is used in, and what removing it would break,
- its versions. The one before the last update has **Go back to it**,
- the **⋯** menu: its log, **Update from a package…** and **Remove…**,
- **For developers**: its id, version, origin and what its tools tell
  agents.

### The plugins that come with Stithy

Every plugin comes from a **catalog**: a folder or an address with an
`index.json` and the packages. Stithy brings a copy of its own catalog
beside the program, so a server without internet has it too.

On a server's first start, Stithy installs the default set, each allowed
what it asks:

| Kind | Plugins |
| --- | --- |
| Harnesses | Claude Code, pi, Oh My Pi, GitHub Copilot CLI, the demo agents |
| Trackers | GitHub, GitLab, Jira Cloud, Jira Server and Data Center, Bitbucket Data Center |
| Apps | [Knowledge](knowledge.md), [Automations](automations.md), [Workflow health](workflows.md#the-workflow-learns), [Budgets](usage.md#budgets) |
| Views | [Whose turn and Table](tasks.md#the-board), [Backlog](tasks.md#the-backlog), [Usage](usage.md#usage-and-cost) |

From then on they are plugins like any other. You can turn one off, update
it or remove it. A removed one stays removed until you install it again.

**Updates.** A plugin from a catalog updates by itself when its catalog
has a newer version. Two kinds wait for an admin instead: a version that
asks for more, and a new major version (2.0 after 1.x, or before 1.0, 0.5
after 0.4). The version before is kept, to go back to. A plugin you
uploaded a package over no longer updates from its catalog.

**Removing.** **Remove** first shows what it does:

- what **breaks**: the workflows that use its steps, the projects importing
  from its tracker,
- what **goes**: its pages, tools and notifications,
- what **stays**.

What a plugin kept is kept, unless you tick **Also delete what it kept**. A
coding agent can't be removed while its sessions run.

The config's `catalogs` names other catalogs ([Catalogs](writing-plugins.md#catalogs)).

**Harnesses.** A harness's page says whether its program is installed, its
version, and what it may do in your agents' accounts ("Run claude · read
and write ~/.claude"). With no harness on, agents can't start, and the start
dialogs say so.

### Adding plugins, workflows and blocks

- **Choose a .stithy file** (or drop it on the page) adds a package.
- **Workflows** and **Blocks** add a catalog's workflows and blocks to
  [your library](workflows.md#the-library). Stithy's catalog has Feature,
  Bugfix, Hotfix and Spike, and the blocks Plan first, Code review, Pull
  request and Release pull request. If one needs plugins not installed,
  **Add and install** installs them too.
- **From plugins** has categories that plugins add. Automations offers
  ready-made automations (CI red → triage, Weekly dependency check, Nightly
  summary). **Add to a project** adds one, paused.
- The workflow and automation editors' **Add** menus end with **More steps
  from plugins…**, which opens the marketplace.

Stithy checks each package: that it is a plugin, and that it uses nothing it
doesn't ask for. Otherwise it is refused, with the reason. Two plugins can't
be the same harness.

A plugin that asks for nothing outside itself runs at once. One that asks
for something **waits for you**: its card says **Allow…**, and what it
brings isn't offered until you allow it.

### Plugin collections

Plugins you and your team make live in **collections**: git repositories of
plugins, one folder each (`<id>/stithy-plugin.toml`), with an `AGENTS.md`
at the root as the agents' guide.

**Marketplace → Development** lists your collections. **New collection**
makes one, for you alone or, on a team, shared with everyone, a group or a
project's members. A collection is not a project. It has no board.

**A remote.** A collection starts on this server alone. **Connect a
remote…** pushes it to a repository on your forge (GitHub, GitLab, Forgejo,
Bitbucket):

- Stithy made an SSH key for the collection, its **deploy key**. Add it to
  the repository once, with write access.
- From then on Stithy fetches, commits, pushes and tags with that key.
- An empty repository gets the collection. A repository with a collection
  already is **joined**, which is how a second server gets it.
- With a read-only key, its plugins can be installed but not developed.

**Developing a plugin:**

1. **New plugin** in a collection asks for a name, and makes the plugin's
   folder on a branch of your own (`dev/<you>/<plugin>`).
2. **New session** on the plugin's page starts an agent in your worktree.
   It knows which plugin it develops, and that `AGENTS.md` is the guide.
3. Tell it what the plugin should do.

**Your working copy.** While you develop a plugin, you see your working
copy instead of the installed version, marked **Development version**.

- Views reload whenever a file changes. Nobody else sees them.
- A working copy's WebAssembly (`plugin.wasm`, built by the agent) runs
  too, for you alone.
- **Stop developing** goes back to the released version. **Show your
  working copy** brings it back.
- A plugin only the server can run (steps and gates, a tracker, a harness,
  a long-lived plugin) can't be yours alone. A plugin manager **tries it on
  this server** instead, for everyone, until **Stop trying**.

**You never handle git.** After each turn of an agent, the changes are
committed as you and pushed. Every five minutes, and before a session
starts, Stithy merges the collection's main branch into everyone's
branches. When that would conflict, it asks the plugin's agent to merge.

**Release…** on the plugin's page makes a version of your working copy:

- It suggests the next version and asks what changed.
- Your branch becomes main at that version, tagged `<plugin>/v<version>`.
- The package goes into the collection's catalog, the `stithy-catalog`
  branch of its repository.
- Where the plugin is installed on this server, it is updated at once.
- A release that stopped half-way is finished by releasing the same
  version again.

**Using a collection's plugins.** A collection's catalog shows in the
marketplace of every server it is connected on, for the collection's
people, under **From** with the collection's name.

- A plugin that can be a person's own (views and tools) shows **Add for**
  the collection's people. Each of them turns it on for themselves (**Turn
  on for me**). Its next releases reach them within five minutes.
- A plugin manager may also install a collection's plugin for everyone.
  Plugins only the server can run come only that way.
- The [plugin policy](#plugin-policy) doesn't trust a collection's
  catalog as it trusts a signed one. The deploy key decides who is trusted.
- On another server, make a collection and connect it to the same remote,
  with its own deploy key.

Collections live in `$XDG_DATA_HOME/stithy/plugin-collections` of the
server's account (`plugin_collections_dir` in the config). A new one starts
with Stithy's plugin template (`plugin-template/`): the `AGENTS.md`, a
README, a `.gitignore` and `stithy-collection.toml`.

### Plugins the assistant has built

Ask the board assistant for what Stithy doesn't do ("a graph of the tasks
and how they link"). It looks in the marketplace first. Then it has an agent
build it as a plugin of one of your collections, and tells you where to
follow the session. You see the working copy at once and release it
yourself. Without a collection, it asks you to make one first.

The agents in development sessions read the guide for writing plugins: the
collection's `AGENTS.md`, and the tool `plugin_guide` (also at
`/plugin-sdk/guide.md`) with the SDK's types.

### What it may do

The install dialog lists what the plugin asks, each with a box:

| Permission | What it allows |
| --- | --- |
| **Reach a host** (`hooks.slack.com`, `*.example.com`, `*` for any) | HTTP requests there. Redirects are followed only to allowed hosts |
| **Reach the addresses of its connections** (a tracker) | The tracker each project's connection names, with its account and token |
| **Reach private networks** | Hosts on the server's own network. Without it, private and local addresses are refused |
| **Keep** some KiB | Its own storage on the server |
| **Parts of Stithy** (views) | Each on its own: read or change tasks, see, start, prompt and stop agents, read code, change worktrees and review comments, read or change knowledge, see people. Always as the person looking, never more than they could |

A view never reaches settings, plugins, accounts, terminals or the
assistant.

A long-lived plugin may also ask to:

| Permission | What it allows |
| --- | --- |
| **Keep** some KiB **in the database** | Tables of its own in Stithy's database, which it may query with SQL. Never Stithy's tables or another plugin's |
| **Hear of** something | Events in the projects it is used in: tasks made, changed or removed, agents that ended, questions answered, a project deleted. Kept until it took them (given up after 8 failed tries) |
| **Take requests at** a name | Anyone may send to `/api/plugins/<id>/hooks/<name>` (a webhook). The plugin checks who sent it |
| **Add to what agents start with** | A paragraph of its own after Stithy's, when an agent starts |
| **Read through the projects' connections** | Issues from trackers and pages from Confluence, with the accounts given there |
| **Call the projects' MCP tools** | The servers in a project's `.mcp.json`, in the project's sandbox, as the person it names |
| **Read the projects' code** (`repository`) | Files and commits of a repository, and a task's working files and changes |
| **Run steps as people** (`steps`) | Create tasks, start agents and run commands as workflows do |
| **Ask people for something** (`needs`) | Put something in a person's list of what waits for them, and notify them |
| **Pause agents** (`holds`) | Stop a project's, task's or person's agents until it lets them go on ([Holds](writing-plugins.md#holds-pausing-agents)) |
| **Send e-mail** (`mail`) | To any address, from the server's sender. Only with `[email]` in the config |
| **Ask people to let it act as them** | Each person decides under **Settings → Account → Plugins acting as you**, never beyond what they could do themselves |

**A harness works in your agents' accounts**, on the
[runner](runners.md) of the person who starts the agent. Allow only
harnesses you trust as much as the agent itself. It asks to:

- **Run** a program (`claude`): the agent itself, found on the runner's
  PATH. Without it, its agents can't start.
- **Read and write** a place (`~/.claude`, `$CLAUDE_CONFIG_DIR`): its
  settings and conversations. Stithy reads the chat from there, and a
  sandboxed agent may change it.

The runner's own `harness_programs` and `harness_files` limit this further,
on the person's machine ([What a runner allows](runners.md#what-a-runner-allows)).

A plugin never gets more than it asked, or what you unticked. A step that
needs more fails and says why, and the workflow goes on by **If it fails**.
**Change…** on its page changes the permissions later.

**Used in** (steps, gates, tools, views): every project, or only the ones
you pick. Elsewhere its steps fail and its views don't show. A harness works
in every project.

### On, off, stopped

- The switch on its line, or **Turn off** on its page, turns a plugin off
  and on.
- A plugin that fails three times in ten minutes (a crash, more than 5
  seconds of work, out of memory) is **stopped**. Its steps fail and its
  gates say no until you press **Turn on**. Every admin is told.
- A stopped harness's agents go on, but Stithy can't follow them, and new
  ones can't start.
- **⋯ → Log** shows what it wrote and every failed call (the last 500
  lines).
- **⋯ → Update from a package…** uploads a newer package. What you allowed
  stays. A version that asks for more waits for you.
- **⋯ → Remove…** deletes it with its storage and log.

### Plugins of your own

Where several people sign in, anyone can add plugins for themselves:
**Settings → Plugins → Your plugins → Add a plugin for yourself**. Only
views and tools for agents can be your own. **Turn on for me** turns it on:

- its views show only to you, and its tools only to your agents,
- it acts as you, never beyond what you could do and what you allowed,
- what it keeps is kept for you alone.

**⋯** on its card changes what it may do, turns it off for you, or removes
it. Uploading a newer package updates it.

**Share…** shares it through the
[team library](workflows.md#sharing-versions-and-updates), with a group,
a project's members or everyone. They find it under **Shared with you**,
and **Turn on for me…** turns it on for them, acting as them. A newer
version reaches everyone using it at once. One that asks for more runs with
what each allowed until they allow the rest. **Stop sharing** turns it off
for the others.

Under **On this server**, everyone sees what the managers installed for
everyone.

### Used by

**Used by everyone**, on a plugin with views or tools, chooses who uses
them: everyone, or members of the groups you tick (Settings → Users). Its
steps, gates, harness, tracker and channel aren't a person's. They work in
the projects it is **Used in**.

### Plugin managers

Besides the admins, the people and groups named under **Who manages
plugins** install plugins for everyone, allow what they ask and choose where
they're used. Under **People's own** they see the plugins people added for
themselves: which, by whom, how many use each, and what it asks. Never what
it shows anyone. **Turn off…** turns one off for everyone.

### Plugin policy

An admin sets the organisation's rules under Settings → Plugins →
**Policy**:

| Rule | What it does |
| --- | --- |
| **Only plugins signed by a key the organisation trusts** | Unsigned plugins can't be added, and those added are turned off. Stithy's own plugins are trusted |
| **Only these plugins** | By id, whoever signed them |
| **People may add plugins for themselves** | Off: nobody adds their own, and existing ones stop |
| **What they may be allowed** | Other sites, private networks, storage, changing tasks, starting agents, changing worktrees, code and knowledge. And whether plugins may bring harnesses, trackers, channels, steps and gates |
| **Where** | In a restricted project, only plugins for everyone run |
| **Catalogs and updates** | The organisation's signed catalogs ([Catalogs](writing-plugins.md#catalogs)). **An admin approves each update** keeps all updates waiting. A **pinned** plugin keeps its version |

To sign a package, make a key on any machine with `stithyd`:

```sh
stithyd plugin key platform.key            # keeps the secret key (mode 0600), prints the public key
stithyd plugin sign --key platform.key task-map.stithy   # signs the package in place (--out for a copy)
```

Paste the public key under the policy's keys. The signature is a file in
the package (`stithy-plugin.sig`) over every other file, so a package changed
after signing is refused.

Saving says which plugins the policy turned off. They can't be turned on
until it allows them again.

### What plugins did

Settings → Plugins → **What plugins did** shows the admins what plugins did,
for the last day up to 180 days:

- every change through the API, agent started, tool called (its name and
  whether it worked, never its input), request to another site,
- every grant, refusal and change to the policy,
- whom the plugin acted as, and in which project.

Reads are counted per person, plugin and project per day. Filter by plugin,
person and kind. **Export CSV** downloads it.

## Using a plugin's steps and gates

A plugin's kinds sit in the editors' add menus beside Stithy's own, tagged
**from** its plugin:

- **Steps** go in a workflow's or an automation's chains. A step goes on
  by **Then**, with the plugin's answer as `{{output}}`. With
  `can_fail = true` it also has **If it fails**.
- **Gates** go under **Gates: before a task enters**, and are asked with
  [Stithy's own](workflow-nodes.md#gates). A gate whose plugin isn't
  running says no.

The inspector shows its settings as a form. Texts take templates
(`{{task.title}}`, `{{doc.summary}}`, `{{input}}`). A node whose plugin was
stopped or removed stays, and fails until the plugin runs again.

## Using a plugin's views

A plugin's views show in the projects it is used in, for everyone who can
open the project:

| View | Where |
| --- | --- |
| **Board view** | A button beside the board's other views |
| **Task tab** | A tab of every task, after Assistant |
| **Page** | In the project's apps, after Knowledge (on a phone under **More**) |
| **Project settings** | A section on the project's settings page |
| **Page in the menu** | Outside projects, in the account menu |

A view may ask you to let its plugin act as you when nobody is looking.
Stithy asks in its own dialog, **Let … act as you?**. Settings → Account →
**Plugins acting as you** shows and takes it back.

**Safety.** A puzzle piece beside a view says whose it is and what it may
do ("Lanes 1.2.0 · by Acme tools … It reads and changes tasks as you"). It
runs in a sealed frame:

- it can't read the page, your session or other sites,
- it can't make requests of its own,
- it does only what it was allowed, as you.

It can still open a link, and so could put what it reads into an address.
Install views only from people you trust with what they may read.

What it isn't allowed, or a move a gate refuses, is shown under the view.
A view that says nothing for 10 seconds shows that it didn't load, with
**Try again**.

## Writing your own

How to build a plugin, its views and its catalog:
[Writing a plugin](writing-plugins.md).
