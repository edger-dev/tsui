{
  description = "Tsui — a data-driven, multi-backend GUI environment";

  inputs.jig.url = "github:edger-dev/jig";

  outputs = { self, jig }:
    let
      workspace = jig.lib.mkWorkspace
        {
          pname = "tsui";
          src = ./.;
        }
        {
          rust = {
            # The packaging modules are NixOS / Home Manager modules, not Rust
            # sources; `hub-console`'s architecture tests read them.
            extraSrc = [ "crates/hub-console/packaging" ];
          };
          kinora = {};
        };

      # The crane build runs `cargo test` in its check phase, and the
      # `hub-console` end-to-end test shells out to `git` (real repo fixtures +
      # `moco-repo`/`moco-nix` operations). `git` is not in the crane sandbox's
      # default `nativeBuildInputs`, so wire it into every package and check.
      withTestTools = system: drv:
        drv.overrideAttrs (old: {
          nativeBuildInputs = (old.nativeBuildInputs or [ ]) ++ [
            jig.inputs.nixpkgs.legacyPackages.${system}.git
          ];
        });

      packages = builtins.mapAttrs
        (system: byName: builtins.mapAttrs (_: withTestTools system) byName)
        workspace.packages;

      checks = builtins.mapAttrs
        (system: byName: builtins.mapAttrs (_: withTestTools system) byName)
        workspace.checks;
    in
    workspace // {
      inherit packages checks;

      # hub-console as a NixOS system service; see the module for options.
      nixosModules.hub-console = { lib, pkgs, ... }: {
        imports = [ ./crates/hub-console/packaging/nixos-module.nix ];
        services.hub-console.package = lib.mkDefault
          self.packages.${pkgs.stdenv.hostPlatform.system}.tsui;
      };

      # hub-console as a Home Manager user service; see the module for options.
      homeModules.hub-console = { lib, pkgs, ... }: {
        imports = [ ./crates/hub-console/packaging/home-module.nix ];
        services.hub-console.package = lib.mkDefault
          self.packages.${pkgs.stdenv.hostPlatform.system}.tsui;
      };
    };
}
