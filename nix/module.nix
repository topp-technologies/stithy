{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.stithy;
  toml = pkgs.formats.toml { };

  credentialPath = "/run/credentials/stithy.service/bootstrap-admin-password";
  smtpCredentialPath = "/run/credentials/stithy.service/smtp-password";

  email = cfg.email;
  sendmail = email.enable && email.transport == "sendmail";
  smtp = email.smtp;
  emailSettings = {
    inherit (email) from transport;
  }
  // lib.optionalAttrs sendmail { sendmail_command = email.sendmailCommand; }
  // lib.optionalAttrs (email.transport == "smtp") (
    {
      inherit (smtp) tls;
    }
    // lib.optionalAttrs (smtp.host != null) { smtp_host = smtp.host; }
    // lib.optionalAttrs (smtp.port != null) { smtp_port = smtp.port; }
    // lib.optionalAttrs (smtp.user != null) {
      smtp_user = smtp.user;
      smtp_password_file = smtpCredentialPath;
    }
  );

  settings = lib.recursiveUpdate (
    {
      listen = "${cfg.listenAddress}:${toString cfg.port}";
      data_dir = cfg.dataDir;
      trust_forwarded_for = cfg.trustForwardedFor;
      allowed_project_roots = cfg.allowedProjectRoots;
    }
    // lib.optionalAttrs (cfg.publicUrl != null) { public_url = cfg.publicUrl; }
    // lib.optionalAttrs (databaseUrl != null) { database_url = databaseUrl; }
    // lib.optionalAttrs (cfg.bootstrapAdmin != null) {
      bootstrap_admin = {
        inherit (cfg.bootstrapAdmin) username;
        password_file = credentialPath;
      };
    }
    // lib.optionalAttrs email.enable { email = emailSettings; }
  ) cfg.settings;

  # Peer authentication over the Unix socket: the database and its role are named after the user.
  localDatabaseUrl = "postgres:///${cfg.user}?host=/run/postgresql&user=${cfg.user}";
  databaseUrl = if cfg.createLocalDatabase then localDatabaseUrl else cfg.databaseUrl;

  configFile = toml.generate "stithy.toml" settings;
in
{
  imports =
    map
      (
        name:
        lib.mkRemovedOptionModule [ "services" "stithy" name ] ''
          Stithy runs agents only on runners, never as the daemon's account:
          set up a runner on this machine with stithy.nixosModules.runner
          (services.stithy-runner.system) and give it the agents there.
        ''
      )
      [
        "tmuxPackage"
        "tmuxSocket"
        "harnesses"
        "extraPackages"
        "agentsOnServer"
      ];

  options.services.stithy = {
    enable = lib.mkEnableOption "Stithy, the web control plane for terminal coding agents";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "stithy.packages.\${system}.default";
      description = "The stithyd package.";
    };

    user = lib.mkOption {
      type = lib.types.str;
      default = "stithy";
      description = ''
        Account the daemon runs as. Agents never run as it: they run on
        runners (`services.stithy-runner`). The default creates a dedicated
        system user.
      '';
    };

    group = lib.mkOption {
      type = lib.types.str;
      default = "stithy";
    };

    listenAddress = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1";
      description = "Bind address. Keep it on loopback and put a TLS reverse proxy in front.";
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 7420;
    };

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
    };

    dataDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/stithy";
    };

    databaseUrl = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "postgres:///stithy?host=/run/postgresql";
      description = "Database URL; defaults to SQLite in the data directory.";
    };

    createLocalDatabase = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Use PostgreSQL on this machine: enables `services.postgresql` with a database and
        role named after `user`, reached over the Unix socket. Replaces `databaseUrl`.
      '';
    };

    publicUrl = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "https://stithy.example.com";
      description = "Externally visible origin, used to reject cross-origin requests.";
    };

    trustForwardedFor = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Take client addresses from X-Forwarded-For (enable behind your reverse proxy).";
    };

    allowedProjectRoots = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "/home/alice/src" ];
      description = "Directories under which projects may be added.";
    };

    bootstrapAdmin = lib.mkOption {
      default = null;
      description = "Admin account created on first start when no users exist.";
      type = lib.types.nullOr (
        lib.types.submodule {
          options = {
            username = lib.mkOption {
              type = lib.types.str;
              default = "admin";
            };
            passwordFile = lib.mkOption {
              type = lib.types.path;
              description = "File holding the initial password (not copied to the store).";
            };
          };
        }
      );
    };

    email = {
      enable = lib.mkEnableOption "notification emails (each user turns them on in Settings)";

      from = lib.mkOption {
        type = lib.types.str;
        example = "Stithy <stithy@example.com>";
        description = "The sender.";
      };

      transport = lib.mkOption {
        type = lib.types.enum [
          "smtp"
          "sendmail"
        ];
        default = "smtp";
        description = ''
          How mail leaves: an SMTP relay (`smtp.*`), or the machine's own
          mail system through `sendmailCommand`, which needs no SMTP settings.
        '';
      };

      sendmailCommand = lib.mkOption {
        type = lib.types.str;
        default = "/run/wrappers/bin/sendmail";
        description = ''
          The sendmail binary (`transport = "sendmail"`). Postfix's
          (`services.postfix`) is setgid, so with sendmail the service runs
          without `NoNewPrivileges`; msmtp's (`programs.msmtp.setSendmail`) isn't:
          set `systemd.services.stithy.serviceConfig.NoNewPrivileges = true` then.
        '';
      };

      smtp = {
        host = lib.mkOption {
          type = lib.types.nullOr lib.types.str;
          default = null;
          example = "mail.example.com";
        };
        port = lib.mkOption {
          type = lib.types.nullOr lib.types.port;
          default = null;
          description = "465 with tls = \"tls\", 587 with \"starttls\", 25 with \"none\", unless set.";
        };
        tls = lib.mkOption {
          type = lib.types.enum [
            "tls"
            "starttls"
            "none"
          ];
          default = "starttls";
          description = "\"none\" (plain text) only to a relay on this machine.";
        };
        user = lib.mkOption {
          type = lib.types.nullOr lib.types.str;
          default = null;
        };
        passwordFile = lib.mkOption {
          type = lib.types.nullOr lib.types.path;
          default = null;
          example = lib.literalExpression ''config.sops.secrets."stithy/smtp".path'';
          description = ''
            File holding the SMTP password (first line). Read by systemd as root
            and passed to the daemon as a credential, so it can stay root-only
            (sops-nix, agenix) and never enters the Nix store.
          '';
        };
      };
    };

    settings = lib.mkOption {
      inherit (toml) type;
      default = { };
      description = "Extra settings merged into config.toml.";
    };
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        assertions = [
          {
            assertion = !(cfg.createLocalDatabase && cfg.databaseUrl != null);
            message = "services.stithy: set either createLocalDatabase or databaseUrl, not both.";
          }
          {
            assertion = !email.enable || email.transport != "smtp" || smtp.host != null;
            message = "services.stithy.email.smtp.host must be set to send by SMTP (or use transport = \"sendmail\").";
          }
          {
            assertion = !email.enable || (smtp.user == null) == (smtp.passwordFile == null);
            message = "services.stithy.email.smtp: set user and passwordFile together.";
          }
        ];

        services.postgresql = lib.mkIf cfg.createLocalDatabase {
          enable = true;
          ensureDatabases = [ cfg.user ];
          ensureUsers = [
            {
              name = cfg.user;
              ensureDBOwnership = true;
            }
          ];
        };

        users.users = lib.mkMerge [
          (lib.mkIf (cfg.user == "stithy") {
            stithy = {
              isSystemUser = true;
              inherit (cfg) group;
              home = cfg.dataDir;
              createHome = true;
              shell = pkgs.bashInteractive;
            };
          })
        ];
        users.groups = lib.mkMerge [
          (lib.mkIf (cfg.group == "stithy") { stithy = { }; })
        ];

        environment.etc."stithy/config.toml".source = configFile;

        systemd.tmpfiles.settings."10-stithy".${cfg.dataDir}.d = {
          inherit (cfg) user group;
          mode = "0750";
        };

        systemd.services.stithy = {
          description = "Stithy daemon";
          wantedBy = [ "multi-user.target" ];
          after = [ "network.target" ] ++ lib.optional cfg.createLocalDatabase "postgresql.target";
          requires = lib.optional cfg.createLocalDatabase "postgresql.target";
          restartTriggers = [ configFile ];
          path = [
            pkgs.git
            pkgs.openssh
            pkgs.coreutils
            pkgs.bash
          ];
          environment.HOME = lib.mkIf (cfg.user == "stithy") cfg.dataDir;
          serviceConfig = {
            ExecStart = "${lib.getExe cfg.package} serve --config ${configFile}";
            User = cfg.user;
            Group = cfg.group;
            Restart = "on-failure";
            RestartSec = 2;
            LoadCredential =
              lib.optional (
                cfg.bootstrapAdmin != null
              ) "bootstrap-admin-password:${cfg.bootstrapAdmin.passwordFile}"
              ++ lib.optional (
                email.enable && email.transport == "smtp" && smtp.passwordFile != null
              ) "smtp-password:${smtp.passwordFile}";
            # A setgid sendmail (Postfix's) can't drop mail with it, so it's off
            # then; with msmtp's, set it back to true.
            NoNewPrivileges = lib.mkDefault (!sendmail);
            ProtectSystem = "full";
            ProtectKernelTunables = true;
            ProtectKernelModules = true;
            ProtectControlGroups = true;
            RestrictSUIDSGID = true;
            LockPersonality = true;
          };
        };

        networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ cfg.port ];
      }
    ]
  );
}
