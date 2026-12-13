# Runners

A **runner** runs a person's agents on a machine, as the account it runs
as. The agents use that account's subscription, git identity, credentials
and tools. Without a runner, a person's agents don't start, and Stithy says
to connect a machine.

- On a server, the runner service beside it runs the admin's agents
  ([Setting it up](deploy.md#setting-it-up), [NixOS](deploy.md#nixos)).
- On your own machine, `stithyd service install` sets yours up.
- Anyone can add a runner on a machine of their own.

## Connecting a machine

1. In Stithy, open Settings → Account → Runners → **Connect a machine**. It
   shows a one-time code (good for 15 minutes) and the command that uses
   it. On the server, `stithyd runner code --user <name>` prints a code too.
2. On the machine, as the account the agents should run as, with `stithyd`
   installed:

   ```sh
   stithyd runner connect https://stithy.example.com --code ABCDE-FGHJK
   ```

   This pairs the machine and stays connected. Its key is kept in
   `~/.local/share/stithy-runner/runner.json`. After that,
   `stithyd runner connect` alone connects again.
3. Sign the agent in on that machine as usual (`claude`) and give git an
   identity.

To keep it running:

| Where | How |
| --- | --- |
| Linux with the packages | `systemctl --user enable --now stithy-runner`, and `loginctl enable-linger` to keep it running while you are logged out |
| NixOS | `imports = [ stithy.nixosModules.runner ]` and `services.stithy-runner.enable = true`. `extraPackages` puts the agents on its PATH |
| A service | `--code-file <path>` instead of `--code`. The file is read only while the runner isn't paired |

The runner connects out to the server over one WebSocket, so the machine
needs no open port. Keep its `stithyd` at the server's version. A runner of
another protocol version doesn't connect, and its log says to update it.

## Where agents work

A runner works in checkouts of its own, never in the server's folders.

- **Your own repository.** If a repository of yours has the project's
  remote, the runner uses it. It looks in the `folders` of its settings (up
  to three levels down) and in `repos`. Task worktrees go in the runner's
  data folder. A bare repository of yours keeps them beside it: `app/.bare`
  gets them in `app/`, and `app.git` gets them in `app/` next to it.
- **Otherwise** the runner clones the project into its data folder.

The runner never touches your own branches or working trees.

Work goes both ways as git snapshots:

- Before an agent starts or a command runs, the server's worktree
  (uncommitted changes included) is brought to the runner.
- What the agent changes comes back to the server while it works (before
  each hook, and at least every 20 seconds) and when it stops.

Reviews, diffs and the board see the work on the server as usual. If both
sides changed the same lines, the file gets conflict markers, and the agent
sees them.

## When a runner is offline

- Its sessions say "… is offline". New agents and commands for it wait and
  start once it is back.
- Agents already running keep working in the runner's tmux. What they report
  meanwhile waits on the machine and reaches the server later.
- **Stop** ends the session at once and stops its agent once the machine is
  back.
- A runner that never comes back keeps its sessions until it is removed.

## More than one machine

- Each person can connect several. The first is the default, and **Make
  default** changes it. The new-session dialog has a **Machine** field.
- **Remove** revokes a runner. It can't connect again until it is paired
  anew, and its sessions end.
- Admins see every runner under Settings → Users.
- **Service accounts** can't sign in, so an admin pairs one for them:
  Settings → Users → its menu → **Connect a machine**. Its automations' agents
  and commands then run there.

**Others in the project** see your agents on your runner. They may stop
them and type into one, after its page says whose agent it is and that they
act as you there. A terminal on the task (a shell on your machine) stays
yours alone.

## What a runner allows

The runner's person decides this in `~/.config/stithy/runner.toml`. The
server can't ask for more.

```toml
folders = ["~/src"]          # repositories to use for projects with the same remote
commands = true              # run the workflow and automation commands you wrote
sandbox = false              # true: start agents only in the sandbox
shell = "/bin/bash"          # task terminals' shell, by default the login shell
harness_programs = ["claude", "pi", "omp", "copilot", "aider"]   # the only programs it starts

[repos]                      # a repository of yours for a remote
"git@forge.example.com:team/app.git" = "~/work/app"

[env.gemini]                 # variables a program gets here, by its name or path
GEMINI_API_KEY = "…"         # an agent's keys stay on the runner, never on the server
```

| Key | Default | What it does |
| --- | --- | --- |
| `harness_programs` | The programs of Stithy's own harnesses (`claude`, `pi`, `omp`, `copilot`) | The only programs it starts, as found on its PATH, `~/.local/bin`, `~/bin` and its Nix profile. Stithy's demo agents always start. An agent an admin adds needs its program here |
| `harness_files` | The places of Stithy's own harnesses (`~/.claude`, `~/.pi/agent`, `~/.omp`, …) | The only places Stithy may read the agents' conversations, sub-agents' notes and settings |
| `env` | None | Variables for a program. Stithy sets none of an agent's own |

A list you set replaces the default, so name the ones you keep too. A
place in `harness_files` is a folder (every file in it), or a folder with
the file names Stithy may read:

```toml
[[harness_files]]
place = "~/.aider"
files = ["*.jsonl", "settings.json"]   # * stands for anything
```

## Git identity

Agents commit with the git identity of their runner's account. Without a
name and an email, their first commit fails ("Author identity unknown").
Set one for that account, on the runner's machine:

```sh
git config --global user.name "Your Name"
git config --global user.email you@example.com
```

A repository's own `user.name` and `user.email` win there.

## A project's environment (direnv, devenv)

A project with an `.envrc` (direnv's, or devenv's `use devenv`) gets its
environment for its agents, workflow commands and task terminals, when
`direnv` is on the runner's PATH.

- Each starts under `direnv exec`. The environment loads once, when it
  starts, outside the [sandbox](sandbox.md).
- direnv loads only what was allowed for the runner's account. Run
  `direnv allow` once in the project's folder.
- A task's new worktree is allowed by itself while its `.envrc` is the same
  as the project's. One changed on the task's branch needs `direnv allow` in
  the worktree.
- Without direnv, or when not allowed, agents start without the environment.
  The runner's log says why.
- A change to the environment reaches an agent when it starts again.

The NixOS runner module puts direnv on the runner's PATH. For devenv, add
`pkgs.devenv` with `services.stithy-runner.extraPackages`.

## Task terminals

Task terminals run the login shell of the runner's account.
`shell = "/bin/bash"` in the runner's settings picks another.
