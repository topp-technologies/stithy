# Configuration

How to set up a server beyond [installing it](deploy.md): the database,
backups, a reverse proxy, notifications, prices and where models run.

## The config file

| Where Stithy runs | Settings |
| --- | --- |
| A server | `/etc/stithy/config.toml`. Its comments explain each key |
| NixOS | The `services.stithy` options, plus anything in `services.stithy.settings` |
| Your own machine | `~/.config/stithy/config.toml` (Linux) or `~/Library/Application Support/Stithy/config.toml` (macOS) |

`stithyd config` prints the settings in force.

**Settings as variables.** Every key of the config file can also be set as
a `STITHY_` variable in the service's environment, in capitals.
`STITHY_DATABASE_URL` sets `database_url`. A key inside a section takes two
underscores: `STITHY_EMAIL__FROM` sets `from` in `[email]`. These stay with
the server. Runners never see them.

## PostgreSQL

The database is SQLite (`stithy.db` in the data directory) unless
`database_url` names a PostgreSQL database. SQLite is enough for a team.
Take PostgreSQL if you already run and back it up.

```sh
sudo -u postgres createuser stithy
sudo -u postgres createdb -O stithy stithy
```

```toml
database_url = "postgres://stithy@localhost/stithy"     # or postgres:///stithy?host=/run/postgresql
```

Keep a URL with a password out of the config file. Put
`STITHY_DATABASE_URL` in a file only root reads, and load it with
`sudo systemctl edit stithy` (`[Service]` and
`EnvironmentFile=/etc/stithy/database.env`).

On NixOS, `services.stithy.createLocalDatabase = true` sets up PostgreSQL on
the same machine, reached over its Unix socket.

Stithy creates its tables at the first start and updates them on upgrades.

## Backups and upgrades

Back up the data directory (`/var/lib/stithy`, or `dataDir`) and, with
PostgreSQL, the database.

| In the data directory | What |
|---|---|
| `stithy.db` | The database, with SQLite |
| `secret.key` | Encrypts tracker tokens and plugins' secret settings, and makes the webhook secrets. Without it they are lost |
| `vapid.key` | Push notifications. With a new one, every device has to turn them on again |
| `uploads/`, `task-files/` | Files attached to tasks and messages |

- For a consistent copy of SQLite while Stithy runs, use
  `sqlite3 /var/lib/stithy/stithy.db ".backup /backup/stithy.db"`. For
  PostgreSQL, use `pg_dump`.
- Agents' work lives in git. Commit and push what you want to keep.

**A new `secret.key`**, when the old one may have leaked:

1. Stop Stithy.
2. Run `stithyd secret-key rotate` as its user (with `--config` if it has
   one). Every secret in the database is sealed with the new key. The old
   key stays as `secret.key.replaced-<time>` for older backups. Delete it
   once they are gone.
3. Start Stithy again.
4. Give each tracker its connection's new webhook secret, and replace the
   tokens the old key could have revealed.

**To upgrade**, install the new package (or switch the flake input and run
`nixos-rebuild switch`). On your own machine, replace the binary and run
`stithyd service install` again. Agents keep running in their tmux
sessions through the restart. The database is updated at the start, and an
older version can't open it afterwards, so take a backup first.

## Reverse proxy

Keep Stithy on `127.0.0.1:7420` (the default `listen`) and let a proxy on
the same machine serve HTTPS. Tell Stithy about it:

```toml
public_url = "https://stithy.example.com"   # for links in emails and push, and a strict Origin check
trust_forwarded_for = true                    # the sign-in limit counts each person, not the proxy
```

On NixOS these are `publicUrl` and `trustForwardedFor`. A proxy on another
machine needs Stithy to listen there (`listen = "0.0.0.0:7420"`, on NixOS
`listenAddress` and `openFirewall`). Let only the proxy reach that port.

The proxy must pass WebSockets through (terminals, live updates and
runners use them) and allow uploads of up to 20 MB.

Caddy:

```
stithy.example.com {
  reverse_proxy 127.0.0.1:7420
}
```

nginx:

```nginx
location / {
  proxy_pass http://127.0.0.1:7420;
  proxy_http_version 1.1;
  proxy_set_header Upgrade $http_upgrade;
  proxy_set_header Connection "upgrade";
  proxy_set_header Host $host;
  proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
  proxy_read_timeout 1h;
  client_max_body_size 25m;
}
```

**Webhooks.** An automation with a webhook trigger has its own address,
`/api/plugins/automations/hooks/run/<token>`. Tools elsewhere (a CI, a chat
bot) reach it through the proxy. The token is the only secret, so serve it
over TLS. To keep webhooks inside, don't proxy
`/api/plugins/automations/hooks/`. See [Automations](automations.md#webhooks).

## Notifications

Stithy tells the people of a project (its members and the admins) when it
needs them:

| What | Who |
| --- | --- |
| An agent asks: a permission prompt, or a question on the task | Everyone |
| A task reaches a person's step (a review, a plan to approve, comments to triage), or its review ran out of rounds | Everyone |
| The assistant proposes a workflow change | Everyone |
| An agent seems stuck, or a task's agent finished its turn | Push only |
| A plugin was stopped after failing too often ([Plugins](plugins.md#on-off-stopped)) | Admins |
| A connection's syncs have failed for an hour ([Connections](connections.md#how-a-connection-fares)) | Admins |

**The bell** in the top bar (on a phone, More → Notifications) lists what
each person was told, newest first. Each item leads to its task, session or
page. It lists everything, even with push and email off, so nothing is
missed. Opening an item marks it read. The same need told again replaces
its line. Each person keeps the newest 200.

**Choosing.** Each person picks under Settings → Notifications, for push
and email alike. Per project they hear *Everything*, *Only mine* (their
tasks, their agents, what is addressed to them) or *Nothing*. A
notification has a short title, the agent and the task's title, never the
agent's output.

### Push

Each person turns on push per device under Settings → Notifications.

- It needs HTTPS (or `localhost`). Serve Stithy through the reverse proxy
  above and set `public_url`.
- The server must reach the browsers' push services over HTTPS (Google,
  Mozilla, Apple, Microsoft).
- On iPhone and iPad, push works only in the installed app (Share → Add to
  Home Screen, iOS 16.4 or later).
- The key pair is made on first start as `vapid.key`. Keep it in backups.

### Email

With an `[email]` section in the config, people can also get emails. They
enter their address and turn email on under Settings → Notifications.

- An email waits 10 minutes by default (each person sets their own). What
  was dealt with by then isn't sent. Other waiting news goes in the same
  email.
- While one of your Stithy pages is open in front of you, emails wait.
- Links need `public_url`.
- Emails that can't go out are tried again every 5 minutes, also after a
  restart.

By SMTP (TLS or STARTTLS, plain text only to a relay on the same machine):

```toml
[email]
from = "Stithy <stithy@example.com>"
smtp_host = "mail.example.com"
# smtp_port = 587               # 465 with tls = "tls", 25 with "none"
# tls = "starttls"              # "tls", "starttls" or "none"
smtp_user = "stithy"
smtp_password_file = "/etc/stithy/smtp-password"
```

Or through the machine's own mail system:

```toml
[email]
from = "Stithy <stithy@example.com>"
transport = "sendmail"
# sendmail_command = "/usr/sbin/sendmail"
```

Postfix's and classic sendmail use a setgid helper, which the unit's
`NoNewPrivileges=true` blocks. Either turn it off
(`sudo systemctl edit stithy`, then `[Service]` and
`NoNewPrivileges=false`), or send to the local Postfix by SMTP
(`smtp_host = "localhost"`, `tls = "none"`). A sendmail that isn't setgid
(msmtp) needs neither.

On NixOS, the module has options for it. The SMTP password is handed over
as a systemd credential, so a root-only secret (sops-nix, agenix) works and
never enters the Nix store:

```nix
services.stithy.email = {
  enable = true;
  from = "Stithy <stithy@example.com>";
  smtp = {
    host = "mail.example.com";
    user = "stithy";
    passwordFile = config.sops.secrets."stithy/smtp".path;
  };
};
```

Or `transport = "sendmail";` (`sendmailCommand` defaults to
`/run/wrappers/bin/sendmail`).

A setup that can't work (no host, an unreadable password file, plain text
to another machine) stops the server at start with the reason. **Send a
test email** in Settings → Notifications checks the rest.

### Channels from plugins

A [notification channel plugin](plugins.md) sends the same notices
elsewhere, such as a team chat. Once an admin installs it, each person turns
it on under Settings → Notifications, says where to send, and picks what it
tells them. **Send a test** shows whether it arrives.

## Prices

Costs are counted at Anthropic's API prices, which Stithy ships. Where yours
differ (Bedrock, Vertex) or a model has none, set them in US dollars per
million tokens, for model ids starting with `model` (the longest match
wins):

```toml
[[prices]]
model = "us.anthropic.claude-sonnet"
input = 3.30
output = 16.50
cache_read = 0.33   # optional, a tenth of the input price when left out
```

On NixOS: `services.stithy.settings.prices`. They apply after a restart.
Settings → Agents → Prices shows what is in force.

## Where models run

Which knowledge an agent may read depends on where its model runs
([labels](knowledge.md#labels)). A model counts as in the cloud unless a
rule says otherwise. Rules match model ids that start with `model`, and the
longest match wins:

```toml
[[model_locations]]
model = "ollama/"
location = "local"     # local, on_prem or cloud
```

On NixOS: `services.stithy.settings.model_locations`. They apply after a
restart. Settings → Agents → Models shows them.

### Label policy

An organisation's rules for labels, which projects can't loosen. All keys
are optional:

```toml
[label_policy]
min_label = "internal"            # the most open label anything may have
cloud_reads_up_to = "public"      # stricter than the default, internal
on_prem_reads_up_to = "internal"  # stricter than the default, confidential
```

### A plugin's configuration

A plugin reads the table named after its id (`config.get()`, see
[Writing a plugin](writing-plugins.md)). Its keys replace the
plugin's defaults. For example, the Knowledge plugin:

```toml
[plugin.knowledge]
keep_ended_days = 180             # ended and rejected entries, kept forever when unset
keep_reads_days = 365             # the record of reads
scan = true                       # turn down secrets and personal data
```

## Plugins and their catalog

Every package brings a copy of Stithy's catalog beside the binary
(`/usr/share/stithy/catalog`, `catalog` next to `stithyd` in the tarballs,
in the package on NixOS). On its first start, a server installs the default
plugins from it, without network. Plugins then update from the catalogs by
themselves: every six hours, and when an admin checks under the
marketplace's **Updates**.

To use other catalogs (a folder, or a signed one at an address, see
[Catalogs](writing-plugins.md#catalogs)), list them all, the copy included:

```toml
catalogs = ["/usr/share/stithy/catalog", "https://plugins.example.com/stithy"]
catalog_keys = ["<its public key>"]
```

On NixOS: `services.stithy.settings.catalogs`. A catalog at an address is
kept under `cache/catalogs` in the data directory, for when it can't be
reached.
