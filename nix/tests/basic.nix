{ self }:
{
  name = "stithy-basic";

  nodes.machine =
    { pkgs, ... }:
    let
      fakeClaude = pkgs.writeShellScriptBin "claude" ''
        exec ${pkgs.nodejs}/bin/node ${../../web/e2e/fake-harness/fake-claude.mjs} "$@"
      '';
    in
    {
      imports = [
        self.nixosModules.default
        self.nixosModules.runner
      ];
      services.stithy = {
        enable = true;
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.stithyd-dev; # shares the checks' dependency build
        bootstrapAdmin.passwordFile = pkgs.writeText "stithy-admin-password" "correct horse battery";
        allowedProjectRoots = [ "/srv/projects" ];
        # The machine's own mail system, no SMTP settings: a stand-in that keeps the message.
        email = {
          enable = true;
          from = "Stithy <stithy@example.com>";
          transport = "sendmail";
          sendmailCommand = "${pkgs.writeShellScript "sendmail" "cat > /var/lib/stithy/sent.eml"}";
        };
      };
      # The runner on the server itself, as stithy-runner, for the admin:
      # paired with a code put in its file.
      services.stithy-runner = {
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.stithyd-dev;
        extraPackages = [ fakeClaude ];
        system = {
          enable = true;
          codeFile = "/run/stithy-runner.code";
          settings.sandbox = true;
        };
      };
      environment.systemPackages = [
        pkgs.curl
        pkgs.jq
        pkgs.git
      ];
    };

  testScript = ''
    machine.wait_for_unit("stithy.service")
    machine.wait_for_open_port(7420)

    health = machine.succeed("curl -sf http://127.0.0.1:7420/api/health | jq -r .status")
    assert health.strip() == "ok", health

    machine.succeed(
      "curl -sf -c /tmp/jar -H 'content-type: application/json' "
      "-d '{\"username\":\"admin\",\"password\":\"correct horse battery\"}' "
      "http://127.0.0.1:7420/api/auth/login | jq -e .csrf_token"
    )
    machine.succeed("curl -sf -b /tmp/jar http://127.0.0.1:7420/api/auth/me | jq -e '.user.username == \"admin\"'")
    machine.fail("curl -sf http://127.0.0.1:7420/api/auth/me")
    # The default set came from the catalog in the package (share/stithy/catalog),
    # and the marketplace offers it, workflows and blocks too.
    machine.succeed("curl -sf -b /tmp/jar http://127.0.0.1:7420/api/plugins | jq -e 'any(.[]; .manifest.id == \"knowledge\")'")
    machine.succeed(
      "curl -sf -b /tmp/jar http://127.0.0.1:7420/api/marketplace "
      "| jq -e '(.catalogs[0].id == \"stithy\") and any(.offers[]; .entry.kind == \"workflow\")'"
    )
    # No runner yet: no agents. The admin's runner on this machine pairs with
    # a code in its file (it tries again until the file is there), as stithy-runner.
    machine.succeed(
      "sudo -u stithy stithyd runner code --config /etc/stithy/config.toml --user admin > /run/stithy-runner.code"
    )
    machine.wait_until_succeeds(
      "curl -sf -b /tmp/jar http://127.0.0.1:7420/api/runners "
      "| jq -e '.[0].online and .[0].os_user == \"stithy-runner\"'",
      timeout=60,
    )
    # Once paired, the code isn't needed: it starts again without it.
    machine.succeed("rm /run/stithy-runner.code && systemctl restart stithy-runner")
    machine.wait_until_succeeds(
      "curl -sf -b /tmp/jar http://127.0.0.1:7420/api/runners | jq -e '.[0].online'", timeout=60
    )

    # An agent runs there, sandboxed (bubblewrap works under the runner's
    # hardening), as stithy-runner; never as the server's account.
    machine.succeed(
      "mkdir -p /srv/projects/demo && cd /srv/projects/demo && git init -q -b main "
      "&& echo hi > README && git add README "
      "&& git -c user.name=t -c user.email=t@t commit -qm init && chown -R stithy /srv/projects"
    )
    csrf = machine.succeed(
      "curl -sf -b /tmp/jar http://127.0.0.1:7420/api/auth/me | jq -r .csrf_token"
    ).strip()
    post = f"curl -sf -b /tmp/jar -H 'content-type: application/json' -H 'x-csrf-token: {csrf}'"
    pid = machine.succeed(
      f"{post} -d '{{\"path\":\"/srv/projects/demo\"}}' http://127.0.0.1:7420/api/projects | jq -r .id"
    ).strip()
    wt = machine.succeed(
      f"curl -sf -b /tmp/jar http://127.0.0.1:7420/api/projects/{pid}/worktrees | jq -r '.[0].id'"
    ).strip()
    sid = machine.succeed(
      f"{post} -d '{{\"worktree_id\":\"{wt}\",\"harness\":\"claude\",\"prompt\":\"hello\"}}' "
      f"http://127.0.0.1:7420/api/projects/{pid}/sessions | jq -r .id"
    ).strip()
    machine.wait_until_succeeds(
      f"curl -sf -b /tmp/jar http://127.0.0.1:7420/api/sessions/{sid} | jq -e '.state == \"idle\" and .sandboxed'",
      timeout=90,
    )
    machine.succeed("pgrep -u stithy-runner -f fake-claude.mjs")
    machine.fail("pgrep -u stithy -f fake-claude.mjs")

    # Notification emails through sendmail: an address, then a test email.
    machine.succeed(
      f"curl -sf -b /tmp/jar -X PUT -H 'content-type: application/json' -H 'x-csrf-token: {csrf}' "
      "-d '{\"prefs\":{\"email\":true},\"email\":\"admin@example.com\"}' "
      "http://127.0.0.1:7420/api/notifications | jq -e '.email_configured'"
    )
    machine.succeed(
      f"curl -sf -b /tmp/jar -X POST -H 'x-csrf-token: {csrf}' "
      "http://127.0.0.1:7420/api/notifications/test-email | jq -e '.to == \"admin@example.com\"'"
    )
    machine.succeed("grep -q 'Subject: Stithy can email you' /var/lib/stithy/sent.eml")
    machine.succeed("grep -q 'To: admin@example.com' /var/lib/stithy/sent.eml")

    # The UI is embedded and client routes fall back to index.html.
    machine.succeed("curl -sf http://127.0.0.1:7420/board | grep -q '<div id=\"root\">'")
  '';
}
