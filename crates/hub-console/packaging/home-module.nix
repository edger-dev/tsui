# hub-console as a Home Manager user service (Linux systemd).
#
# The User Manager counterpart of ./nixos-module.nix: the same
# `services.hub-console` options, running under
# `systemd.user.services.hub-console`. Start at boot needs lingering
# (`users.users.<name>.linger = true`).
#
# A `launchd.agents` variant is intentionally not provided: the console is a
# read-only hub/HTTP consumer and the fleet runs it on Linux hosts.
{ config, lib, pkgs, ... }:
let
  cfg = config.services.hub-console;

  environment = lib.mapAttrsToList (k: v: "${k}=${v}") (
    cfg.extraEnvironment
    // cfg.proxyEnv
    // {
      HUB_ADDR = cfg.hubAddr;
      HUB_CONSOLE_LISTEN = cfg.listenAddr;
    }
  );
in
{
  options.services.hub-console = {
    enable = lib.mkEnableOption "the hub-console fleet console";

    package = lib.mkOption {
      type = lib.types.package;
      description = "Package providing the `hub-console` binary.";
    };

    hubAddr = lib.mkOption {
      type = lib.types.str;
      example = "127.0.0.1:15400";
      description = "Address of the hub this console dials (`HUB_ADDR`).";
    };

    listenAddr = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1:8090";
      example = "0.0.0.0:8090";
      description = "HTTP listen address for the console UI (`HUB_CONSOLE_LISTEN`).";
    };

    environmentFile = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = lib.literalExpression "[ \"/run/secrets/hub-console.env\" ]";
      description = ''
        `EnvironmentFile=` entries for the service; use one for secrets such as
        `HUB_AUTH_TOKEN`, which must not appear in the Nix store.
      '';
    };

    proxyEnv = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      example = { HTTPS_PROXY = "http://127.0.0.1:8080"; NO_PROXY = "127.0.0.1,localhost"; };
      description = ''
        Explicit proxy environment for the service (`HTTP_PROXY`, `HTTPS_PROXY`,
        `NO_PROXY`, ...), merged into the service environment.
      '';
    };

    extraEnvironment = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      description = "Extra environment variables for the service.";
    };
  };

  config = lib.mkIf cfg.enable {
    systemd.user.services.hub-console = {
      # No network ordering: a user manager has no network-online.target, and
      # the console reconnects to the hub forever, so it needs none.
      Unit.Description = "hub-console — the fleet console";

      Service = {
        Type = "simple";
        ExecStart = "${cfg.package}/bin/hub-console";
        Restart = "on-failure";
        RestartSec = 5;
        Environment = environment;
        EnvironmentFile = cfg.environmentFile;
      };

      Install.WantedBy = [ "default.target" ];
    };
  };
}
