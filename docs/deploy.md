# Installing Stithy

Stithy is one program, `stithyd`. It has two roles:

- **The server** serves the web app and keeps the data. It listens on
  `127.0.0.1:7420`.
- **Runners** run the agents. A runner is `stithyd runner connect` on some
  machine, running as the account the agents should use. Stithy never
  starts a runner itself and never runs an agent as the server's account.

It runs on **Linux** and **macOS**, and on **Windows** in WSL2.

There are two ways to set it up:

| | What you get | How |
| --- | --- | --- |
| **On a server** | Stithy as a system service, and a runner service beside it with an account of its own. People can add runners on their own machines | The packages below |
| **On your own machine** | Stithy for you alone, as your own account, with your runner beside it. The way to go on macOS and Windows | [On your own machine](#on-your-own-machine) |

To reach a server, open Stithy on it, use an SSH tunnel (`ssh -L
7420:127.0.0.1:7420 server`), a VPN such as Tailscale, or a TLS
[reverse proxy](configuration.md#reverse-proxy).

## What you need

- Linux or macOS (on Windows, WSL2).
- `git`. Where a runner runs, also `tmux`, and on Linux `bubblewrap` for
  the agents' [sandbox](sandbox.md). The packages bring or require them.
- At least one agent program, installed and signed in for the runner's
  account: [Claude Code](https://code.claude.com/docs/en/overview), pi or
  Oh My Pi. Stithy brings no model. Agents use your own subscription or API
  key.
- For push notifications on phones: a hostname with HTTPS.

**Settings** live in `/etc/stithy/config.toml` on a server, and in the
`services.stithy` options on NixOS ([Configuration](configuration.md)).

## Linux

| Distribution | How |
| --- | --- |
| Ubuntu, Debian | [The Debian package](#debian-and-ubuntu) |
| Fedora, RHEL 9, Rocky, Alma | [The RPM](#fedora-and-rhel-9) |
| Arch | [The AUR package](#arch-linux) `stithy-bin` |
| NixOS | [The module](#nixos) |
| Any other with systemd | [The install script](#other-distributions) |

These set Stithy up as a server. On your own Linux desktop you can also
run it as yourself: [On your own machine](#on-your-own-machine).

### NixOS

```nix
# flake.nix
{
  inputs.stithy.url = "github:topp-technologies/stithy";

  outputs = { nixpkgs, stithy, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      modules = [
        stithy.nixosModules.default
        stithy.nixosModules.runner
        ({ pkgs, ... }: {
          services.stithy = {
            enable = true;
            publicUrl = "https://stithy.example.com";
            trustForwardedFor = true;
            allowedProjectRoots = [ "/srv/src" ];
            bootstrapAdmin.passwordFile = "/run/secrets/stithy-admin";
          };
          # The runner on this machine, for the admin's agents.
          services.stithy-runner = {
            extraPackages = [ pkgs.claude-code ];
            system = {
              enable = true;
              codeFile = "/var/lib/stithy-runner/pairing-code";
            };
          };
        })
      ];
    };
  };
}
```

- **The server** runs as the system user `stithy`, with its home in
  `dataDir` (`/var/lib/stithy`). The file in `bootstrapAdmin.passwordFile`
  creates the first admin. It must exist at the first start and hold a
  password of at least 10 characters.
- **The runner** (`services.stithy-runner.system`) runs as its own account
  `stithy-runner`. `system.user` picks another, for example your own login
  if you are the only person. `extraPackages` puts the agents on its PATH,
  next to tmux, git, direnv and bubblewrap. `system.settings` holds the
  runner's own [settings](runners.md#what-a-runner-allows).

Pair the runner once with a code from the server. It reads `codeFile` only
while it isn't paired yet:

```sh
sudo -u stithy stithyd runner code --config /etc/stithy/config.toml --user admin \
  | sudo tee /var/lib/stithy-runner/pairing-code
```

Then sign the agent in once for that account (`sudo -u stithy-runner -i
claude`) and give git an identity there ([Git identity](runners.md#git-identity)).

People who run agents on their own NixOS machines use
`services.stithy-runner.enable` there ([Runners](runners.md)).

### Debian and Ubuntu

Tested on Ubuntu 24.04 and Debian 12. Download the package of a release and
install it. It brings `tmux`, `git` and `bubblewrap`:

```sh
sudo apt install ./stithy_0.1.0-1_amd64.deb
```

On Ubuntu 23.10 and later, AppArmor stops bubblewrap from making a sandbox
unless a profile allows it. A session's header says when its agent runs
without the sandbox. Then go on with [Setting it up](#setting-it-up).

### Fedora and RHEL 9

Tested on Fedora, RHEL 9 and Rocky Linux 9. The RPM needs `tmux`, `git`
and `bubblewrap`, all in the distribution's own repositories (on RHEL 9 in
BaseOS and AppStream):

```sh
sudo dnf install ./stithy-0.1.0-1.x86_64.rpm
```

With SELinux enforcing, let the reverse proxy connect:
`setsebool -P httpd_can_network_connect 1`. Then go on with
[Setting it up](#setting-it-up).

### Arch Linux

The AUR package `stithy-bin` installs the release's binary, the units and
the config: `yay -S stithy-bin`, or `makepkg -si` from the AUR (its
PKGBUILD is `packaging/arch` in the repository). Then go on with
[Setting it up](#setting-it-up).

### Other distributions

On any other distribution with systemd, install `tmux`, `git` and
`bubblewrap`, then run the script. It downloads the static binary and
installs the units and the config, but doesn't start anything:

```sh
curl -fsSL https://raw.githubusercontent.com/topp-technologies/stithy/main/packaging/install.sh | sudo sh
```

### Setting it up

After the Debian package, the RPM, the AUR package or the script:

**1. Start the server.** It runs as the system user `stithy` (home
`/var/lib/stithy`):

```sh
sudoedit /etc/stithy/config.toml        # e.g. allowed_project_roots, public_url
sudo -u stithy stithyd user add admin --admin   # asks for a password, creates the database too
sudo systemctl enable --now stithy
```

**2. Pair and start the runner.** It runs as its own system user
`stithy-runner` (home `/var/lib/stithy-runner`), which can't read the
server's data. The code works once, within 15 minutes. The runner reads
it only while it isn't paired, and then uses a key of its own:

```sh
sudo -u stithy stithyd runner code --config /etc/stithy/config.toml --user admin \
  | sudo tee /etc/stithy/runner.code
sudo systemctl enable --now stithy-runner
```

**3. Install an agent for the runner's user** and sign it in once. Claude
Code's installer puts it in `/var/lib/stithy-runner/.local/bin`, which the
service searches. An agent installed for everyone (in `/usr/local/bin`)
works too:

```sh
sudo -u stithy-runner -i                 # a shell as the runner's user
curl -fsSL https://claude.ai/install.sh | bash
claude                                   # sign in, then quit
git config --global user.name "Stithy agents"
git config --global user.email agents@example.com
```

Settings → Account → Runners shows the runner online. Settings → System →
Harnesses lists the agents found. If a service doesn't start,
`journalctl -u stithy` or `journalctl -u stithy-runner` says why.

**Your repositories.** The server reads them as `stithy`. Clone them in a
folder it can read and write, or give it a group's access. Without
`allowed_project_roots`, an admin may add any repository the server can
read. Agents never work in these folders. A runner works in
[checkouts of its own](runners.md#where-agents-work).

## macOS

On a Mac, Stithy runs as your own account
([On your own machine](#on-your-own-machine)). Install it with Homebrew,
which brings tmux too:

```sh
brew install topp-technologies/stithy/stithy
```

Or take the release's binary (Apple silicon, or `x86_64` for an Intel Mac):

```sh
brew install tmux
mkdir -p ~/.local/bin
curl -fsSL https://github.com/topp-technologies/stithy/releases/latest/download/stithyd-aarch64-macos.tar.gz | tar -xz -C ~/.local/bin stithyd
```

Git comes with Apple's command line tools. macOS has no
[sandbox](sandbox.md): agents run as they would in your own terminal.

## Windows

Stithy runs in WSL2, the Linux inside Windows, and you open it in your
Windows browser.

1. In PowerShell as administrator, run `wsl --install -d Ubuntu`. Restart
   and create your Linux user when Ubuntu asks.
2. In the Ubuntu window, run `sudo apt install tmux git bubblewrap`, then
   install Stithy and an agent as on
   [your own machine](#on-your-own-machine).
3. Open <http://localhost:7420> in Windows.

Keep your repositories inside Linux (`~/src`, not `/mnt/c/…`). Git and the
agents are much faster there, and Windows reaches them as
`\\wsl$\Ubuntu`. `stithyd service install` needs systemd, which Ubuntu on
WSL has on by default.

## On your own machine

On a laptop or desktop, Stithy runs for you alone, as your own account and
without root. Your runner runs beside it, so agents use your own sign-ins
and git identity.

| | Settings | Data |
| --- | --- | --- |
| Linux | `~/.config/stithy/config.toml` | `~/.local/share/stithy` |
| macOS | `~/Library/Application Support/Stithy/config.toml` | The same folder |

On Linux, take the release's static binary (`aarch64` for ARM) and install
`tmux`, `git` and `bubblewrap` from your distribution. On macOS, see
[macOS](#macos).

```sh
mkdir -p ~/.local/bin
curl -fsSL https://github.com/topp-technologies/stithy/releases/latest/download/stithyd-x86_64-linux.tar.gz | tar -xz -C ~/.local/bin stithyd
```

Then create your account and start both services:

```sh
stithyd user add me --admin   # your account in Stithy, asks for its password
stithyd service install                                # Stithy and your runner, now and at every login
```

What `stithyd service install` does:

- It sets up two systemd user units on Linux, or two launchd agents on
  macOS: the server and your runner.
- It pairs the runner with your Stithy account. With several accounts, pick
  one with `--user <name>`.
- It remembers your `PATH`, so the runner finds the agents your shell
  finds. Run it again after installing an agent somewhere new.

`stithyd service uninstall` stops both. The data stays. On Linux, user
units stop when you log out, unless `loginctl enable-linger` is on.

This mode applies whenever `stithyd` runs neither as root nor with
`/etc/stithy/config.toml` present. `--config` picks another file.

## After installing

1. Open Stithy and sign in with the account you created.
2. Check that your runner is online (Settings → Account → Runners) and
   that git has an identity for its account ([Git identity](runners.md#git-identity)).
3. Start the [tutorial](tutorial.md) from the Projects page. It needs no
   model.
4. Add your own project: a git repository on the server's machine.

Then set up what else the server needs, such as a reverse proxy, email or
PostgreSQL ([Configuration](configuration.md)), and connect more machines
for agents ([Runners](runners.md)).

## Your account

The first account is created at installation (`stithyd user add` or
`bootstrap_admin`). An admin adds more people under Settings → Users or with
`stithyd user add` ([Working as a team](team.md)). People sign in with a
username and a password of at least 10 characters. There is no single
sign-on yet.

Change your password and display name under Account. If you forget the
password, reset it on the server. This also signs you out everywhere:

```sh
echo 'a new password' | sudo -u stithy stithyd user passwd admin
```
