# hub-console as a NixOS system service.
#
# For the fleet console host: a system-wide `systemd.services.hub-console` that
# dials the hub as a `ConsumerApiClient`, follows `fleet.` retained events into
# an in-memory `FleetStore`, and serves the console UI over HTTP. The console
# keeps no state on disk, so the unit needs no state directory.
#
# Options map to the env vars `Config::from_env` reads in
# crates/hub-console/src/lib.rs (`HUB_ADDR`, `HUB_CONSOLE_LISTEN`,
# `HUB_AUTH_TOKEN`). The same options are exposed by ./home-module.nix for Home
# Manager hosts.
{ config, lib, pkgs, ... }:
let
  cfg = config.services.hub-console;

  # Validate a `host:port` (or `[ipv6]:port`) listen address and return the
  # TCP port the firewall should open when `openFirewall` is enabled.
  listenPort =
    let
      match = builtins.match ".*:([0-9]+)" cfg.listenAddr;
      port = if match != null then lib.toInt (builtins.head match) else null;
    in
    if port == null || port < 1 || port > 65535 then
      throw "services.hub-console.listenAddr must be host:port (or [ipv6]:port), got: ${cfg.listenAddr}"
    else
      port;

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

    user = lib.mkOption {
      type = lib.types.str;
      default = "hub-console";
      description = ''
        User the console runs as. The default creates a dedicated system user
        (`users.users.hub-console`); override with an existing user and `group`
        to run under a static identity.
      '';
    };

    group = lib.mkOption {
      type = lib.types.str;
      default = "hub-console";
      description = "Group the console runs as.";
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

    openFirewall = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Open the local port parsed from `listenAddr` in the firewall. Only
        meaningful when the console does not bind loopback.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    users.users = lib.optionalAttrs (cfg.user == "hub-console") {
      hub-console = {
        isSystemUser = true;
        group = cfg.group;
      };
    };
    users.groups = lib.optionalAttrs (cfg.group == "hub-console") {
      hub-console = { };
    };

    systemd.services.hub-console = {
      description = "hub-console — the fleet console";
      wantedBy = [ "multi-user.target" ];
      after = [ "network-online.target" ];
      wants = [ "network-online.target" ];

      serviceConfig = {
        Type = "simple";
        User = cfg.user;
        Group = cfg.group;
        # hub-console writes no state: it is a pure hub/HTTP consumer daemon,
        # so the unit runs with read-only strict hardening and no state dir.
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        ExecStart = "${cfg.package}/bin/hub-console";
        Restart = "on-failure";
        RestartSec = 5;
        Environment = environment;
        EnvironmentFile = cfg.environmentFile;
      };
    };

    networking.firewall.allowedTCPPorts = lib.optional cfg.openFirewall listenPort;
  };
}
