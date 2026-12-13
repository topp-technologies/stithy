# Stithy

![Stithy, where your agents do the hammering: the board in a browser and on a phone, the tasks waiting for you, each with its next step](site/public/media/readme.webp)

Stithy runs your coding agents on your own machine or server and puts
their work on a board of tasks. You drive it from the browser, on a desktop
or a phone. It runs Claude Code, pi, Oh My Pi, GitHub Copilot CLI and any
agent that speaks the Agent Client Protocol (ACP).

| | |
| --- | --- |
| **Tasks** | Each task holds its agents, plans, reviews, changes and questions. A workflow you pick per project moves it along (plan, build, review, pull request) and starts agents as it goes |
| **Chat or terminal** | A session is a chat, or the agent's own terminal UI in tmux, which you can also attach to over SSH. It keeps working when you close the browser |
| **Review** | Line comments on a task's changes follow the code. Then a pull request on GitHub, GitLab or Bitbucket Data Center. Issues from Jira, GitHub and GitLab come in as tasks |
| **Yours** | Your own subscriptions or API keys. Agents in a sandbox on Linux. What they cost per task and project. For one person or a team |
| **Plugins** | Agents, trackers, steps, tools for agents, board views and pages, as sandboxed WebAssembly. An agent can build one for you |

## Install

On Linux, for yourself. You need `tmux`, `git` and `bubblewrap` from your
distribution, and an agent such as Claude Code, installed and signed in.

```sh
mkdir -p ~/.local/bin
curl -fsSL https://github.com/topp-technologies/stithy/releases/latest/download/stithyd-x86_64-linux.tar.gz | tar -xz -C ~/.local/bin stithyd
stithyd user add me --admin   # asks for your password
stithyd service install       # Stithy and your runner, now and at every login
```

Then open <http://127.0.0.1:7420>. [Install and run](docs/deploy.md) has
packages for Debian, Ubuntu, Fedora, RHEL 9, Arch and NixOS, a server for a
team, macOS, and Windows (WSL2).

## Documentation

- [The tutorial](docs/tutorial.md): ten minutes with an example project and a
  demo agent, no model or API key needed.
- [The documentation](docs/README.md): tasks, workflows, review,
  connections, automations, plugins, working as a team.
- [Everything Stithy has](docs/features.md), and
  [what changes from release to release](CHANGELOG.md).
- [Writing a plugin](docs/writing-plugins.md).

The documentation is also at <https://stithy.topp.cc/docs>.

## Contributing

Contributions are welcome. Questions go to
[Discussions](https://github.com/topp-technologies/stithy/discussions).

- [Developing Stithy](docs/development.md): the setup, with Nix and devenv
  on any Linux or macOS.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to send a change. Each commit is
  signed off (`git commit -s`).
- [AGENTS.md](AGENTS.md): the layout, and the rules that are easy to miss.
- Security issues: [SECURITY.md](SECURITY.md).

## License

Copyright 2026 Thomas Topp.

Stithy is under the [Apache License 2.0](LICENSE). What plugins are built
from is freer, so a plugin can be under any license:

| What | License |
| --- | --- |
| The SDK for plugins: what the server serves under `/plugin-sdk/`, the plugin interface, the SDK crates | MIT or Apache 2.0, at your option |
| The plugin template and the example plugins | MIT No Attribution |

[NOTICE](NOTICE) lists the files.
