{ self }:
{
  name = "stithy-postgres";

  nodes.machine =
    { pkgs, ... }:
    {
      imports = [ self.nixosModules.default ];
      services.stithy = {
        enable = true;
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.stithyd-dev; # shares the checks' dependency build
        createLocalDatabase = true;
        bootstrapAdmin.passwordFile = pkgs.writeText "stithy-admin-password" "correct horse battery";
        # An SMTP password in a root-only file, as sops-nix leaves it.
        email = {
          enable = true;
          from = "Stithy <stithy@example.com>";
          smtp = {
            host = "localhost";
            tls = "none";
            user = "stithy";
            passwordFile = "/run/secrets/smtp-password";
          };
        };
      };
      systemd.services.stithy-secret = {
        wantedBy = [ "stithy.service" ];
        before = [ "stithy.service" ];
        serviceConfig.Type = "oneshot";
        script = "install -D -m 0400 -o root /dev/null /run/secrets/smtp-password && echo s3cret-smtp > /run/secrets/smtp-password";
      };
      environment.systemPackages = [
        pkgs.curl
        pkgs.jq
      ];
    };

  testScript = ''
    machine.wait_for_unit("stithy.service")
    machine.wait_for_open_port(7420)

    # The daemon read the root-only password (it stops at start otherwise);
    # the config only points at the credential.
    machine.succeed("grep -q 'smtp_password_file = \"/run/credentials/stithy.service/smtp-password\"' /etc/stithy/config.toml")
    machine.fail("grep -rq s3cret-smtp /etc/stithy")
    machine.fail("sudo -u stithy cat /run/secrets/smtp-password")

    machine.succeed(
      "curl -sf -c /tmp/jar -H 'content-type: application/json' "
      "-d '{\"username\":\"admin\",\"password\":\"correct horse battery\"}' "
      "http://127.0.0.1:7420/api/auth/login | jq -e .csrf_token"
    )
    machine.succeed("curl -sf -b /tmp/jar http://127.0.0.1:7420/api/auth/me | jq -e '.user.username == \"admin\"'")

    # The data went to Postgres, not to a SQLite file.
    users = machine.succeed("runuser -u stithy -- psql -At stithy -c 'SELECT username FROM users'")
    assert users.strip() == "admin", users
    machine.fail("test -e /var/lib/stithy/stithy.db")

    # A restart keeps the account and the login.
    machine.systemctl("restart stithy.service")
    machine.wait_for_open_port(7420)
    machine.succeed("curl -sf -b /tmp/jar http://127.0.0.1:7420/api/auth/me | jq -e '.user.username == \"admin\"'")
  '';
}
