{ self }:
# Runners, where Stithy's agents run (Stithy never starts one itself):
#
# - `enable`: a machine whose people run their agents on it, as themselves.
#   Each pairs once (`stithyd runner connect <url> --code <code>`), and from
#   then on a user service of theirs keeps the runner connected.
# - `system.enable`: a runner as a system service, as an account of its own
#   (`stithy-runner`), for one Stithy user: on the server itself, next to
#   `services.stithy`, or on a build machine.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.stithy-runner;
  sys = cfg.system;
  toml = pkgs.formats.toml { };

  # What agents need besides the harnesses.
  basePath = [
    pkgs.git
    pkgs.tmux
    # The agents' sandbox.
    pkgs.bubblewrap
    # A project's .envrc (also devenv's), loaded for its agents.
    pkgs.direnv
    pkgs.openssh
    pkgs.bash
    pkgs.coreutils
  ];

  settingsFile = toml.generate "runner.toml" sys.settings;
in
{
  options.services.stithy-runner = {
    enable = lib.mkEnableOption "a user service that keeps each paired person's Stithy runner connected";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.stithyd;
      defaultText = lib.literalExpression "stithy.packages.\${system}.stithyd";
      description = "The stithyd package (the runner is `stithyd runner connect`).";
    };

    extraPackages = lib.mkOption {
      type = lib.types.listOf lib.types.package;
      default = [ ];
      example = lib.literalExpression "[ pkgs.claude-code ]";
      description = "Programs the agents need on their PATH (the harnesses, compilers); git and tmux are there anyway.";
    };

    system = {
      enable = lib.mkEnableOption ''
        a runner as a system service, as its own account, for one Stithy
        user's agents (on the server itself, or a build machine)
      '';

      user = lib.mkOption {
        type = lib.types.str;
        default = "stithy-runner";
        description = ''
          The account the agents run as. The default creates a system user
          whose home is `/var/lib/stithy-runner`: sign the agents in there
          (`sudo -u stithy-runner -i claude`) and give git an identity.
        '';
      };

      url = lib.mkOption {
        type = lib.types.str;
        default = "http://127.0.0.1:7420";
        example = "https://stithy.example.com";
        description = "The Stithy server it pairs with (only needed to pair).";
      };

      codeFile = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        example = "/run/secrets/stithy-runner-code";
        description = ''
          A file holding a one-time pairing code, read while the runner isn't
          paired yet: on the server, `sudo -u stithy stithyd runner code
          --config /etc/stithy/config.toml --user <name>` prints one (good for
          15 minutes). Without it, pair once by hand as the account:
          `stithyd runner connect <url> --code <code>`.
        '';
      };

      settings = lib.mkOption {
        inherit (toml) type;
        default = { };
        example = {
          sandbox = true;
          folders = [ "/srv/src" ];
        };
        description = "The runner's own settings (runner.toml): what it lets the server do here.";
      };
    };
  };

  config = lib.mkMerge [
    (lib.mkIf cfg.enable {
      environment.systemPackages = [ cfg.package ];
      systemd.user.services.stithy-runner = {
        description = "Stithy runner: runs this person's agents";
        wantedBy = [ "default.target" ];
        after = [ "network-online.target" ];
        # Only for people who paired: the pairing is theirs to make.
        unitConfig.ConditionPathExists = "%h/.local/share/stithy-runner/runner.json";
        path = basePath ++ cfg.extraPackages;
        serviceConfig = {
          ExecStart = "${lib.getExe cfg.package} runner connect";
          Restart = "on-failure";
          RestartSec = 10;
          # Refused for good (removed under Settings → Account → Runners).
          RestartPreventExitStatus = 3;
          # The tmux server holding the agents must survive the runner's restarts.
          KillMode = "process";
        };
      };
    })

    (lib.mkIf sys.enable {
      environment.systemPackages = [ cfg.package ];
      users.users = lib.mkIf (sys.user == "stithy-runner") {
        stithy-runner = {
          isSystemUser = true;
          group = "stithy-runner";
          home = "/var/lib/stithy-runner";
          createHome = true;
          shell = pkgs.bashInteractive;
        };
      };
      users.groups = lib.mkIf (sys.user == "stithy-runner") { stithy-runner = { }; };

      systemd.services.stithy-runner = {
        description = "Stithy runner: runs agents as ${sys.user}";
        wantedBy = [ "multi-user.target" ];
        wants = [ "network-online.target" ];
        after = [
          "network-online.target"
        ]
        ++ lib.optional (config.services.stithy.enable or false) "stithy.service";
        restartTriggers = [ settingsFile ];
        path = basePath ++ cfg.extraPackages;
        environment.HOME = config.users.users.${sys.user}.home;
        serviceConfig = {
          ExecStart = lib.escapeShellArgs (
            [
              (lib.getExe cfg.package)
              "runner"
              "connect"
              sys.url
              "--settings"
              "${settingsFile}"
            ]
            ++ lib.optionals (sys.codeFile != null) [
              "--code-file"
              sys.codeFile
            ]
          );
          User = sys.user;
          Restart = "on-failure";
          RestartSec = 10;
          # Removed on the server: pair it again rather than retrying.
          RestartPreventExitStatus = 3;
          # The tmux server holding the agents must survive the runner's restarts.
          KillMode = "process";
          NoNewPrivileges = true;
          ProtectSystem = "full";
          # Not ProtectKernelTunables: with parts of /proc mounted over, the
          # kernel won't let bubblewrap mount the agents' own /proc.
          ProtectKernelModules = true;
          ProtectControlGroups = true;
          RestrictSUIDSGID = true;
          LockPersonality = true;
        };
      };
    })
  ];
}
