# The sandbox

On Linux, agents run in a [bubblewrap](https://github.com/containers/bubblewrap)
sandbox by default. It protects the files of the account the agents run as,
which is their [runner](runners.md)'s account.

| Inside the sandbox, an agent… | |
| --- | --- |
| **can change** | Its worktree, and its harness's own settings (see below) |
| **can read** | The rest of the system, read-only: programs, libraries, `/etc`. Its own project, read-only |
| **can't read** | The home folder (`~/.ssh`, `~/.aws`, browser data…), other projects, Stithy's data |
| **can commit** | The repository's git folder is writable, except `config` and `hooks/`, so git can't run the agent's code outside the sandbox |
| **gets** | An empty home folder and an empty `/tmp`, both thrown away afterwards |
| **keeps** | The network, which the model APIs need |

The harnesses' own settings it may change:

| Harness | Settings |
| --- | --- |
| Claude Code | `~/.claude`, `~/.claude.json`, or `$CLAUDE_CONFIG_DIR` |
| pi | Its agent folder, and Claude Code's files for the pi-claude-bridge extension |
| Oh My Pi | `~/.omp` |

pi's compile caches (`jiti`, `node-compile-cache`) are kept between
sessions in `~/.cache/stithy/sandbox-tmp`. Without them, every start would
compile all of pi's extensions again.

A **read-only library agent** gets a read-only worktree, so it can't write
even with tools Stithy doesn't know.

**Terminals.** A terminal opened on a task runs outside the sandbox, as the
runner's account. **Terminal in the sandbox** in the task's menu opens one
inside it, to see what the agents see.

**What it doesn't do.** It is a boundary for files, not a full jail. An
agent can still reach the network, and its MCP tools run outside the
sandbox. What an agent reads and writes goes to the model's provider, as
anywhere else. Nothing goes to the makers of Stithy.

## Settings

The server's config file sets the defaults (`/etc/stithy/config.toml`, on
NixOS `services.stithy.settings`):

```toml
[sandbox]
enabled = true        # sandbox every agent
required = true       # don't start an agent that can't be sandboxed
home_read = [".gitconfig", ".config/git"]   # from the home folder, read-only
home_write = []                             # from the home folder, writable
```

- **Per project** (Project settings → Sandbox): turn it off (with a
  warning), or open more of the home folder. For example `.ssh` to push, or
  `.config/gh` for GitHub (read-only), or `.cache` for build caches
  (writable).
- **Per library agent**: *Never sandboxed*, for example for one that
  deploys.
- **Per runner**: `sandbox = true` in its `runner.toml` starts its agents
  only in the sandbox.

Changes apply to agents started or resumed afterwards. Settings → System
shows the server's setting.

**Is this agent sandboxed?** Each session shows a shield in its header
(amber when not sandboxed). Its details say why not:

- off in the server's config,
- off for the project,
- a library agent that is never sandboxed,
- bubblewrap doesn't work on the runner,
- a session started before Stithy had the sandbox.

## Requirements

The runner's machine needs `bwrap` (bubblewrap) on its PATH, and
unprivileged user namespaces. The packages and the NixOS runner module bring
it. When it is missing and `required` is on, agents don't start, and the
error says what to install.

macOS has no sandbox. Agents run there as they would in your own terminal.

## How it works

Each agent's command becomes `bwrap … -- <harness>`. bubblewrap:

1. shows `/` read-only,
2. puts empty folders over `/home`, `/root`, `/run/user`, `/tmp`,
   `/var/tmp`, the agent's home, Stithy's data and the project roots,
3. opens again what the agent needs: its worktree, its project (read-only),
   the repository's git folder, its harness's settings, the session's
   attachments, the programs on PATH and the configured home paths.

Its arguments go in a file, because they would make the command line too
long for tmux.
