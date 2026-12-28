self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.todo;
  settingsFormat = pkgs.formats.toml { };
  # systemd copies the token here (LoadCredential), readable by the service only.
  credentials = "/run/credentials/todo-server.service";
  # Default database in the service's StateDirectory.
  defaultDb = "/var/lib/todo/todo.db";
  dbPath = cfg.server.settings.database.path or defaultDb;
  # `settings.ntfy.token_file`, such as a sops secret: handed over like the token.
  ntfyTokenFile = cfg.server.settings.ntfy.token_file or null;
  settings =
    lib.recursiveUpdate (lib.recursiveUpdate { database.path = defaultDb; } cfg.server.settings)
      (
        {
          server =
            lib.optionalAttrs (cfg.server.tokenFile != null) { token_file = "${credentials}/token"; }
            // lib.optionalAttrs (cfg.server.readTokenFile != null) {
              read_token_file = "${credentials}/read-token";
            };
        }
        // lib.optionalAttrs (ntfyTokenFile != null) { ntfy.token_file = "${credentials}/ntfy-token"; }
      )
  // lib.optionalAttrs (cfg.server.web != null) { web.dir = "${cfg.server.web}"; };
  configFile = settingsFormat.generate "todo-server.toml" settings;
  vFlag = n: lib.optionalString (n > 0) "-${lib.concatStrings (lib.replicate n "v")}";
  serverPort = cfg.server.settings.server.port or 3000;
  verbose = lib.mkOption {
    type = lib.types.ints.between 0 3;
    default = 1;
    description = "0 = warn, 1 = info, 2 = debug, 3 = trace.";
  };
  hardening = {
    NoNewPrivileges = true;
    PrivateTmp = true;
    ProtectSystem = "strict";
    ProtectKernelTunables = true;
    ProtectControlGroups = true;
    RestrictSUIDSGID = true;
    Restart = "on-failure";
  };
in
{

  options.services.todo = {
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.server;
      description = "Package with the todo-server binary.";
    };

    server = {
      enable = lib.mkEnableOption "todo server";
      inherit verbose;
      user = lib.mkOption {
        type = lib.types.str;
        default = "todo";
        description = "User the server runs as. Owns the database.";
      };
      group = lib.mkOption {
        type = lib.types.str;
        default = "todo";
      };
      settings = lib.mkOption {
        inherit (settingsFormat) type;
        example = {
          server.port = 3000;
          # Public HTTPS URL: turns on OAuth for claude.ai connectors (needs tokenFile).
          server.publicUrl = "https://todo.wallago.xyz";
          database.path = "/var/lib/todo/todo.db";
          # Host names MCP clients use for /mcp.
          mcp.allowedHosts = [
            "localhost"
            "127.0.0.1"
            "::1"
            "todo.wallago.xyz"
          ];
          # Daily digest of due todos, at 09:00 in the system's time zone.
          ntfy = {
            url = "http://127.0.0.1:5507";
            topic = "todo";
            token_file = "/run/secrets/todo-ntfy-token";
          };
        };
        description = ''
          Written to config.toml. `database.path` defaults to
          /var/lib/todo/todo.db; if set, it must be absolute: a relative path
          would resolve inside the Nix store. `ntfy.token_file` is handed to
          the service as a systemd credential, so it can stay root-only.
        '';
      };
      tokenFile = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        example = "/run/agenix/todo-token";
        description = ''
          File holding the bearer token for /api and /mcp, e.g. an agenix or
          sops-nix secret. It can stay root-only. A string, not a Nix path,
          so the token stays out of the Nix store. null: no auth.
        '';
      };
      web = lib.mkOption {
        type = lib.types.nullOr lib.types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.web;
        defaultText = lib.literalExpression "todo.packages.\${system}.web";
        description = ''
          The built web app, served at / (an offline copy of the todo list
          for phones and browsers). null: no web app.
        '';
      };
      readTokenFile = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        example = "/run/agenix/todo-read-token";
        description = ''
          File holding a read-only token for GET /api/agenda, also accepted
          as ?token= (phone widgets like KWGT can't set headers). Use a
          different value from tokenFile. Needs tokenFile.
        '';
      };
    };

    firewallInterfaces = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "wg0" ];
      description = "Open the server port on these interfaces only.";
    };
  };

  config = lib.mkMerge [
    (lib.mkIf cfg.server.enable {
      assertions = [
        {
          assertion = lib.hasPrefix "/" dbPath;
          message = "services.todo.server.settings.database.path must be an absolute path.";
        }
        {
          assertion = cfg.server.readTokenFile == null || cfg.server.tokenFile != null;
          message = "services.todo.server.readTokenFile needs services.todo.server.tokenFile.";
        }
      ];

      users.users = lib.mkIf (cfg.server.user == "todo") {
        todo = {
          isSystemUser = true;
          group = cfg.server.group;
        };
      };
      users.groups = lib.mkIf (cfg.server.group == "todo") { todo = { }; };

      systemd.services.todo-server = {
        description = "Todo server";
        wantedBy = [ "multi-user.target" ];
        after = [ "network.target" ];
        serviceConfig =
          hardening
          // {
            ExecStart = "${lib.getExe' cfg.package "todo-server"} --config ${configFile} ${vFlag cfg.server.verbose}";
            User = cfg.server.user;
            Group = cfg.server.group;
            UMask = "0077";
            # /var/lib/todo, owned by the service user.
            StateDirectory = "todo";
            StateDirectoryMode = "0700";
            ReadWritePaths = [ (dirOf dbPath) ];
          }
          // {
            LoadCredential =
              lib.optional (cfg.server.tokenFile != null) "token:${cfg.server.tokenFile}"
              ++ lib.optional (
                cfg.server.readTokenFile != null
              ) "read-token:${cfg.server.readTokenFile}"
              ++ lib.optional (ntfyTokenFile != null) "ntfy-token:${ntfyTokenFile}";
          };
      };

      networking.firewall.interfaces = lib.genAttrs cfg.firewallInterfaces (_: {
        allowedTCPPorts = [ serverPort ];
      });
    })
  ];
}
