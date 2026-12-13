{
  description = "Stithy: web control plane for terminal coding agents";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    crane.url = "github:ipetkov/crane";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      crane,
      rust-overlay,
    }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f (pkgsFor system));
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ (import rust-overlay) ];
        };
      packagesFor = pkgs: import ./nix/package.nix { inherit pkgs crane; };
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          p = packagesFor pkgs;
        in
        {
          default = p.stithyd;
          inherit (p)
            stithyd
            stithyd-static
            stithyd-dev
            stithy-web
            stithy-plugins
            stithy-catalog
            ;
        }
      );

      checks = forAllSystems (
        pkgs:
        let
          p = packagesFor pkgs;
        in
        {
          # Not the release build: the packages job and releases make it; a check would
          # compile every dependency once more in that profile.
          inherit (p)
            clippy
            tests
            plugin-tests
            web-lint
            ;
          nixos = pkgs.testers.runNixOSTest (import ./nix/tests/basic.nix { inherit self; });
          nixos-postgres = pkgs.testers.runNixOSTest (import ./nix/tests/postgres.nix { inherit self; });
          nixos-runner = pkgs.testers.runNixOSTest (import ./nix/tests/runner.nix { inherit self; });
        }
      );

      nixosModules.default = import ./nix/module.nix { inherit self; };
      nixosModules.stithy = self.nixosModules.default;
      nixosModules.runner = import ./nix/runner.nix { inherit self; };

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
