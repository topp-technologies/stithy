# Security

Stithy runs coding agents on your machines and holds tokens for your
trackers and forges, so a security problem in it matters. Thank you for
reporting one.

## Reporting a vulnerability

Please don't open a public issue. Report it privately through GitHub:
the repository's **Security** tab → **Report a vulnerability**. Say what
you found, how to reproduce it, which version (Settings → System) and
setup (one person or several, the sandbox on or off, runners), and what
someone could do with it.

You get an answer within a week. Once it is fixed and released, the
advisory names you, unless you'd rather it didn't.

## Supported versions

Before 1.0, fixes go into the latest release only. Update to it before
reporting, if you can.

## What counts

Anything that lets someone do more than Stithy says they may, for example:

- signing in without a password, or acting as another person,
- a plugin, or a view in its frame, reaching beyond what it was allowed,
- an agent leaving its sandbox while the sandbox is on,
- a runner taking another person's work, or the server sending it some,
- secrets (tracker tokens, a plugin's secret settings, an agent's
  environment) reaching a person or a plugin they aren't meant for.

These known limits are documented and aren't vulnerabilities by
themselves:

- Agents on macOS run without a sandbox.
- A person's runner trusts the server it is paired with.
- Whoever controls the server's account can act as it.

What an agent can reach is in [Sandbox](docs/sandbox.md), what a runner
allows in [Runners](docs/runners.md#what-a-runner-allows).
