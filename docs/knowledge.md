# Knowledge

While agents plan and build a task, they read tickets, pages, files and
code, and ask you things. What they learn would end with their session. A
project's **Knowledge** keeps it: short facts, each with where it came from,
reviewed by a person and handed to the agents of later tasks.

Knowledge is a [plugin that comes with Stithy](plugins.md#the-plugins-that-come-with-stithy)
(`plugins/knowledge`). An admin can turn it off in Settings → Plugins. Its
entries stay, and come back when it is turned on again. Removing it deletes
them. Labels and where models run are Stithy's own, because task files have
labels too.

## An entry

An entry is one fact:

| Part | What |
| --- | --- |
| **K12** | Its number in the project, which agents and people refer to it by |
| **Title** and **text** | The fact in one line, and a few sentences of Markdown |
| **Category** | One of the project's: Requirement, Decision, Architecture, Convention, Gotcha and Glossary, until you change them |
| **Tags** and **topic** | To find it by, and a feature or area to read it with its kind |
| **Label** | Which models may read it ([Labels](#labels)) |
| **Sources** | Where it came from (below) |
| Origin | The task it was learned on, who wrote it (an agent and its model, or a person) and how often agents read it |

Each source is one of:

| Source | What |
| --- | --- |
| **code** | A file and lines, pinned to the commit it was read at |
| **page** | A document by its address: docs, Confluence, a wiki |
| **issue** | An issue's key and link |
| **file** | A file given to the task |
| **answer** | What a person answered |
| **MCP tool** | What a tool returned, with the address it leads to. The agent names the tool it called, and Stithy finds the call in its transcript |
| **person** | Someone's own word |
| **entry** | On a shared copy, the entry it follows |

A source can quote the words the fact rests on.

## Where entries come from

**Agents propose them** with `knowledge_propose`. Stithy turns a proposal
down when:

- it has no source,
- its text is longer than the project allows (the agent is asked to shorten
  it),
- its category isn't one of the project's,
- it cites code that isn't in the agent's working directory.

When the project already has an entry with much the same title, the
proposal isn't saved. The agent sees that entry instead, and leaves it,
proposes a correction (`replaces`), or says it is a different fact.

**Your answers** to agents' questions are kept as accepted entries in
**Decision**, with the question as the title.

**You add them** on the Knowledge page (**Add**). An entry you write is
accepted. Without a source, you are its source.

## Review

An agent's proposal is **To review**. Its own task's agents use it at once,
marked as not reviewed. Other tasks see it only once a person accepts it.
The Knowledge tab in the top bar shows how many wait.

On the **Knowledge** page, or in the **Knowledge** part of a task's
details, you can:

- **Accept** a proposal,
- **Reject** it (it is kept, but used nowhere),
- **Edit** it first, then **Save and accept**,
- **Accept all** at once.

A correction for an accepted entry replaces that entry once you accept it.
The old one is kept, marked **Replaced**.

Anyone in the project can edit and delete accepted entries.

**Finding entries.** The page filters by **To review**, **Accepted** or
**All**, by category, topic, label and tag, and searches titles, texts, tags
and topics. **K8** (or **8**) finds that entry. The filters are in the
page's address, so you can link a view.

**K8** in a chat, a summary, a task's description or an entry is a link to
that entry. The command palette (Ctrl+K) finds entries too.

A task's knowledge also lists **What its agents read**: the pages, files and
MCP tools in its agents' transcripts.

## Out of date

Stithy checks whether an entry's sources still say what they said. It does
this itself, with no agent and no tokens:

- when an agent reads the entry in full (if the last check is more than an
  hour old),
- once a day, for every entry in use,
- when you press **Check the sources now** (↻).

| Source | How it is checked |
| --- | --- |
| Code | The cited lines on the project's base branch. Lines that moved are found again. Code not on the base branch yet waits until it is |
| Issue | Its title and description. An issue not imported is read through one of the project's connections. A new comment alone doesn't count |
| Page | Its ETag, else its text without markup. A page on one of the project's Confluence sites, by its version. Other pages that need signing in aren't checked |
| MCP tool | Called again, once a project owner ticked the tool as safe ([below](#mcp-tools-called-again)). Else as a page, by its address |
| File, answer, person | Not checked: they don't change |

A source with a **quote** counts as changed only once the quoted words are
gone. So a page whose menu or date changed stays fresh.

**Before the merge**, a task's knowledge lists under **Changed on this
task's branch** the entries whose cited lines the task changes. Nothing is
marked until the change reaches the base branch.

**When a source changed** (⚠ **Changed**) or is gone (⚠ **Gone**), the
entry is **Out of date**. The page has a tab for those, **Show the change**
shows what changed, and agents see the entry marked. Then:

- **Still true** takes the sources as they are now. A source that is gone
  is dropped, if the entry has others.
- **Recheck with an agent** starts a session that checks the entry and
  proposes a correction for you to review.
- Or edit it yourself.

### Confluence

Project settings → **Connections** → **Confluence** (owners, with the Jira Cloud
plugin): add a site with its address and a token.

| Site | Address | Account and token |
| --- | --- | --- |
| Cloud | `https://acme.atlassian.net` | Your e-mail and an [API token](https://id.atlassian.com/manage-profile/security/api-tokens) |
| Data Center | Its address | A personal access token, no account |

With the Jira Server and Data Center plugin, the section is **Confluence
Data Center**. Stithy signs in once to try it, and keeps the token
encrypted. A source on that site is then checked by the page's version, and
its text compared when the version changed.

Stithy doesn't read link-local addresses (such as a cloud's metadata
service).

## Disputed

An entry is **disputed** when something says it is wrong:

- an agent says so with `knowledge_dispute`, naming another entry or a
  source as it is now,
- you press the flag (**Dispute**) on an entry and say why.

No side wins by itself: code shows what is built, not always what is
wanted. Until a person settles it, both entries are marked for every agent,
and the page has a **Disputed** tab. You settle it on the entry:

| Choice | What happens |
| --- | --- |
| **K1 holds** or **K2 holds** | The other is replaced by it |
| **Both hold** | Each where it applies, which you write down so agents can tell them apart |
| **No longer true** | The entry is kept, marked, and given to no agent |

A replaced entry keeps when it stopped holding, so the history stays.

## Labels

Every entry has a label, from open to closed:

| Label | Which models read it |
| --- | --- |
| Public, Internal | Every model |
| Confidential | Models on your own servers (`on_prem`) or on the machine itself (`local`) |
| Restricted | Only models on the machine itself (`local`) |

- New entries get the project's default (Project settings → **Knowledge** →
  **Label of new entries**, Internal unless changed). The agent that
  proposes an entry may set a closer one.
- People read every label.
- A task's **files** have a label too, next to each under **Attachments**.
  A session whose model may not read a file starts without it, and its
  prompt names the file, so the agent can ask you.

**Where a model runs** is set in the server's config. The longest matching
rule wins, and a model no rule names counts as in the cloud. Settings →
Agents → Models shows the rules.

```toml
[[model_locations]]
model = "ollama/"      # model ids that start with this
location = "local"     # local, on_prem or cloud

[[model_locations]]
model = "vllm/"
location = "on_prem"
```

Stithy holds back only what it hands out. An agent with a shell in the
repository can still read the repository itself.

## What agents get

An agent on a task starts with a short list in its instructions: one line
per entry its model may read ("K12 Session tokens expire after 30 minutes
(Architecture, auth; session)"), marked when not reviewed, out of date or
disputed. The entries are picked in this order:

1. the task's own entries,
2. those whose words match the task's title, description and labels,
3. the most recently changed.

An agent without a task starts with the project's accepted entries, newest
first. The list stops at the project's budget, and holds no texts, so the
agent's context stays small. Under it come your guidelines, the longest text
an agent may propose, and the categories.

Agents read the rest with their tools:

| Tool | What it does |
| --- | --- |
| `knowledge_search` | Finds entries by words, category, topic or tag, best first, with the start of each text |
| `knowledge_get` | Up to ten entries in full, by number or topic: text, sources, what changed, open disputes |
| `knowledge_propose` | Proposes a new entry, or a correction of one (`replaces`) |
| `knowledge_dispute` | Says an entry is wrong |

An agent reads only accepted entries and its own task's proposals. The
assistant uses the same tools. It looks in the knowledge before passing an
agent's question to you.

## Team knowledge

Where several people sign in, Knowledge says who sees an entry, and shares
it with other projects. On an entry's card, **Who sees it…** and **Share…**
open its dialog. **Limited or shared**, beside the states, lists those
entries.

- **Who sees it.** An entry can be limited to some people and groups.
  Nobody else in the project sees it, nor do their agents. Only its writer
  and the project's owners limit it. Owners and admins always see every
  entry. Such an entry is marked "Only: …".
- **Reviewers.** Project settings → Reviewers and reads → **Reviewers**
  names who accepts and rejects proposals. With nobody named, every member
  does.
- **Sharing.** An accepted entry can be shared with another project you
  work in. That project gets an accepted copy ("Follows K2 of …") that
  changes with the entry. Once you stop sharing, it stays as its own entry.

## Knowledge governance

For an organisation that has to answer for what its agents read:

| Part | What |
| --- | --- |
| **Reads** | Every entry an agent is given is recorded with the person, the model and the time. Project settings → Reviewers and reads → **What agents read** lists them for the owners |
| **Policy** | `[label_policy]` in the server's config ([Label policy](configuration.md#label-policy)) sets the most open label allowed, and stricter limits per model location. Projects can't loosen it |
| **Retention** | Ended and rejected entries are removed after some days, and the record of reads after a year (`[plugin.knowledge]`, [A plugin's configuration](configuration.md#a-plugins-configuration)) |
| **Scanning** | An entry that seems to hold a secret (a key, token, password) or personal data (an e-mail address, a card number, an IBAN) is turned down. Addresses at `example.com` and placeholders like `<token>` pass |

## Settings

Project settings → **Knowledge** (owners):

| Setting | Default |
| --- | --- |
| **Guidelines for agents** | "One fact per entry, at most three sentences. State what is true, not how you found it. Name the file, ticket or page." |
| **Categories** | Requirement, Decision, Architecture, Convention, Gotcha, Glossary |
| **Longest text an agent proposes** | 600 characters (100 to 4000) |
| **List at an agent's start** | 1500 tokens (0 to 8000, about 4 characters each). At 0, agents get only the count and the tools |
| **Label of new entries** | Internal |

## MCP tools called again

A source from an MCP tool (a wiki page, a ticket, a database row) keeps the
call: the server, the tool and its arguments. Nothing is called again until
a project owner allows it:

1. Project settings → Knowledge → **MCP tools called again to check
   sources**.
2. **Find read-only tools** starts each server of the project's `.mcp.json`
   as you, and ticks those it marks read-only (`readOnlyHint`).
3. Tick only tools that only read, and press **Save**.

A check then calls the tool with the agent's arguments (`stithyd mcp-call`),
in the project's sandbox, on the runner of the person whose agent made the
call. It compares the answer with the first one, as for a page.

Stithy calls only the servers in the project's `.mcp.json`: a command
(stdio), or an address (HTTP) with a token in a header from the environment
(`"Authorization": "Bearer ${WIKI_TOKEN}"`). A server elsewhere, one that
signs in with OAuth, or one on the old SSE transport isn't called. Its
sources are checked by the page they lead to.

## Search

Entries are searched by their words (title, text, tags and topic), with
SQLite's full-text index (FTS5) or a Postgres text index. Words match as
they are or by their start, in any language, without stemming.
