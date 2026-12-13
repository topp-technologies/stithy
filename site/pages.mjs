// The files of docs/ that the website publishes, in the order of its menu.

export const REPO = "https://github.com/topp-technologies/stithy";

export const groups = ["Start", "Using Stithy", "Teams and features", "Developing"];

export const pages = [
  { file: "README.md", group: "Start", label: "Overview" },
  {
    file: "deploy.md",
    group: "Start",
    label: "Install and run",
    description: "Install Stithy on Linux, macOS or Windows (WSL2): on your own machine, or on a server with a runner beside it.",
  },
  { file: "runners.md", group: "Start", description: "Runners, the machines where agents run: connecting one, where agents work, what a runner allows, git identity and direnv." },
  { file: "configuration.md", group: "Start", description: "Configuring a Stithy server: PostgreSQL, backups and upgrades, a reverse proxy, push, email and chat notifications, prices, where models run, catalogs." },
  { file: "tutorial.md", group: "Start", description: "A ten-minute tour of Stithy with an example project and a demo agent: no model or API key needed." },
  { file: "sandbox.md", group: "Start", description: "What an agent can and can't touch in its bubblewrap sandbox, and how to set it per server, project and runner." },
  { file: "architecture.md", group: "Start", description: "How Stithy's code is built: from the whole picture down to its crates and modules, and how the daemon, agents, workflows, runners and plugins work together." },
  { file: "tasks.md", group: "Using Stithy", description: "A task's page: its timeline, going back to any moment, its changes and line comments, a terminal of your own." },
  { file: "workflows.md", group: "Using Stithy" },
  { file: "workflow-nodes.md", group: "Using Stithy", description: "Every trigger and step of a workflow's graph, and a workflow as JSON." },
  { file: "review.md", group: "Using Stithy", label: "Code review and pull requests" },
  { file: "connections.md", group: "Using Stithy" },
  { file: "automations.md", group: "Using Stithy" },
  { file: "plugins.md", group: "Using Stithy", description: "Plugins: coding agents, trackers, channels, steps, tools for agents and pages. Adding one, what it may do, where it's used." },
  { file: "knowledge.md", group: "Using Stithy", description: "What tasks learn, kept as short facts with their sources, reviewed by a person and handed to later tasks' agents." },
  { file: "usage.md", group: "Using Stithy", label: "Usage and budgets", description: "What agents use and cost, per task, person and model, and budgets that pause them at a limit." },
  { file: "assistant.md", group: "Using Stithy", label: "Assistant and agent tools" },
  { file: "library.md", group: "Using Stithy", label: "Agents" },
  { file: "team.md", group: "Teams and features", label: "Working as a team" },
  { file: "features.md", group: "Teams and features", description: "Everything Stithy has, for one person and for a team." },
  { file: "development.md", group: "Developing", description: "Developing Stithy: Nix and devenv on any Linux (RHEL 9 too) or macOS, the development instance, the checks and the browser tests." },
  { file: "writing-plugins.md", group: "Developing", label: "Writing a plugin", description: "Writing a Stithy plugin: the package and manifest, harnesses, trackers, channels, tools, steps and gates, views and their SDK, catalogs and long-lived plugins." },
];
