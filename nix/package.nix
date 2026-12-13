{ pkgs, crane }:
let
  inherit (pkgs) lib;
  cargoToml = lib.importTOML ../Cargo.toml;
  version = cargoToml.workspace.package.version;

  stithy-web = pkgs.stdenvNoCC.mkDerivation (finalAttrs: {
    pname = "stithy-web";
    inherit version;
    src = lib.fileset.toSource {
      root = ../web;
      fileset = lib.fileset.difference ../web (
        lib.fileset.unions [
          (lib.fileset.maybeMissing ../web/node_modules)
          (lib.fileset.maybeMissing ../web/dist)
          (lib.fileset.maybeMissing ../web/e2e-results)
        ]
      );
    };
    nativeBuildInputs = [
      pkgs.nodejs_22
      pkgs.pnpm_12
      pkgs.pnpmConfigHook
    ];
    pnpmDeps = pkgs.fetchPnpmDeps {
      inherit (finalAttrs) pname version src;
      pnpm = pkgs.pnpm_12;
      fetcherVersion = 4;
      hash = "sha256-y1EQJ38LUsCiFuLtvPVaDfriCr5rTJwk/sLf+8xpkmA=";
    };
    buildPhase = ''
      runHook preBuild
      pnpm build
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      cp -r dist $out
      runHook postInstall
    '';
  });

  toolchain = p: p.rust-bin.stable.latest.minimal.override { extensions = [ "clippy" ]; };
  craneLib = (crane.mkLib pkgs).overrideToolchain toolchain;

  # The WebAssembly plugins (plugins/, a workspace of its own), built offline here;
  # crates/plugin-dist embeds what this makes (STITHY_PLUGINS_DIST) instead of
  # running cargo itself.
  craneLibWasm = (crane.mkLib pkgs).overrideToolchain (
    p: p.rust-bin.stable.latest.minimal.override { targets = [ "wasm32-wasip2" ]; }
  );
  # A workspace of plugins, built for wasm32-wasip2: each component with its
  # manifest beside it (harness-pi → harness_pi.wasm, harness_pi.toml).
  wasmPlugins =
    {
      pname,
      dir,
      fileset,
      meta ? { },
    }:
    let
      args = {
        inherit pname version meta;
        src = lib.fileset.toSource {
          root = ../.;
          inherit fileset;
        };
        cargoLock = dir + "/Cargo.lock";
        cargoToml = dir + "/Cargo.toml";
        postUnpack = ''
          cd $sourceRoot/${lib.removePrefix "${toString ../.}/" (toString dir)}
          sourceRoot="."
        '';
        strictDeps = true;
      };
    in
    {
      inherit args;
      package = craneLibWasm.buildPackage (
        args
        // {
          CARGO_BUILD_TARGET = "wasm32-wasip2";
          doCheck = false;
          installPhaseCommand = ''
            mkdir -p $out
            cp target/wasm32-wasip2/release/*.wasm $out/
            for manifest in */stithy-plugin.toml; do
              dir=$(dirname "$manifest")
              cp "$manifest" "$out/''${dir//-/_}.toml"
            done
            # Plugins of views alone: their manifests only.
            if [ -d views ]; then
              mkdir -p $out/views
              for manifest in views/*/stithy-plugin.toml; do
                dir=$(basename "$(dirname "$manifest")")
                cp "$manifest" "$out/views/$dir.toml"
              done
            fi
          '';
        }
      );
      # Their own tests (run natively) and clippy.
      tests =
        let
          testArgs = args // {
            pname = "${pname}-tests";
          };
        in
        craneLib.cargoTest (
          testArgs
          // {
            cargoArtifacts = craneLib.cargoClippy (
              testArgs
              // {
                cargoArtifacts = craneLib.buildDepsOnly testArgs;
                cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
              }
            );
            cargoTestExtraArgs = "--workspace";
          }
        );
    };

  corePlugins = wasmPlugins {
    pname = "stithy-plugins";
    dir = ../plugins;
    fileset = lib.fileset.unions [
      ../plugins
      ../crates/plugin-host/wit
      # Guests use the core's types (harness plugins); its manifest inherits from the root's.
      ../Cargo.toml
      ../crates/core
    ];
  };
  stithy-plugins = corePlugins.package;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      # Tests read the catalog's workflows and items.
      ../catalog
      # The guide for agents that build plugins is made of these.
      ../docs/plugins.md
      ../docs/writing-plugins.md
      # A new plugin collection's files.
      ../plugin-template
    ];
  };

  commonArgs = {
    inherit src version;
    pname = "stithyd";
    strictDeps = true;
    STITHY_PLUGINS_DIST = stithy-plugins;
  };
  cargoArtifacts = craneLib.buildDepsOnly commonArgs;

  # Tests and clippy skip the release profile: its thin LTO and single codegen unit cost
  # minutes per run and buy a test nothing. Line tables keep panics' backtraces readable.
  devArgs = commonArgs // {
    CARGO_PROFILE = "dev";
    CARGO_PROFILE_DEV_DEBUG = "line-tables-only";
  };
  # Clippy, the tests and the VM tests' stithyd share this one build of the
  # dependencies: each profile (and target) compiles all of them again, wasmtime
  # and all, which is most of a check's time.
  devArtifacts = craneLib.buildDepsOnly devArgs;

  # The catalog that comes with Stithy (its default set, workflows, blocks
  # and ready-made automations), laid out as share/stithy/catalog: the local
  # copy a package installs beside the binary. The tool links stithyd, so it is
  # built from the same dependencies as the stithyd it goes with.
  mkCatalog =
    {
      craneLib,
      args ? { },
      cargoArtifacts,
    }:
    let
      tool = craneLib.buildPackage (
        commonArgs
        // args
        // {
          inherit cargoArtifacts;
          pname = "stithy-catalog-tool";
          cargoExtraArgs = "--locked -p stithy-catalog-tool";
          doCheck = false;
          meta.mainProgram = "stithy-catalog";
        }
      );
    in
    pkgs.runCommand "stithy-catalog-${version}" { } ''
      ${lib.getExe tool} --out $out/share/stithy/catalog \
        --views ${stithy-web}/plugin-views --library ${../catalog/library} --items ${../catalog/items}
    '';
  stithy-catalog = mkCatalog { inherit craneLib cargoArtifacts; };

  mkStithyd =
    {
      craneLib,
      args ? { },
      cargoArtifacts,
      features ? [ ],
    }:
    let
      catalog = mkCatalog { inherit craneLib args cargoArtifacts; };
    in
    craneLib.buildPackage (
      commonArgs
      // args
      // {
        inherit cargoArtifacts;
        cargoExtraArgs =
          "--locked -p stithyd"
          + lib.optionalString (features != [ ]) " --features ${lib.concatStringsSep "," features}";
        # Only the final crate sees the web build, so dependency builds stay cached.
        STITHY_WEB_DIST = stithy-web;
        doCheck = false;
        # The catalog beside the binary: a new server installs the default set from it.
        postInstall = ''
          mkdir -p $out/share/stithy
          cp -r --no-preserve=mode ${catalog}/share/stithy/catalog $out/share/stithy/catalog
          for f in ${../LICENSE} ${../LICENSE-MIT} ${../NOTICE} ${../THIRD-PARTY-LICENSES}; do
            install -Dm0644 $f $out/share/licenses/stithy/''${f#*-}
          done
        '';
        meta = {
          description = "Web control plane for terminal coding agents";
          license = lib.licenses.asl20;
          mainProgram = "stithyd";
          platforms = lib.platforms.linux;
        };
      }
    );

  # Fully static musl build for non-Nix distributions (RHEL 9 & co.).
  musl = pkgs.pkgsStatic;
  muslTarget = musl.stdenv.hostPlatform.rust.rustcTarget;
  muslCC = "${musl.stdenv.cc}/bin/${musl.stdenv.cc.targetPrefix}cc";
  craneLibStatic = (crane.mkLib pkgs).overrideToolchain (
    p: p.rust-bin.stable.latest.minimal.override { targets = [ muslTarget ]; }
  );
  staticArgs = commonArgs // {
    CARGO_BUILD_TARGET = muslTarget;
    CARGO_BUILD_RUSTFLAGS = "-C target-feature=+crt-static";
    "CARGO_TARGET_${lib.toUpper (builtins.replaceStrings [ "-" ] [ "_" ] muslTarget)}_LINKER" = muslCC;
    "CC_${builtins.replaceStrings [ "-" ] [ "_" ] muslTarget}" = muslCC;
    HOST_CC = "${pkgs.stdenv.cc}/bin/cc";
  };
  staticArtifacts = craneLibStatic.buildDepsOnly staticArgs;
in
rec {
  inherit
    stithy-web
    stithy-plugins
    stithy-catalog
    ;

  # The plugins' own tests (the harnesses' and trackers' code, run natively)
  # and clippy over plugins/, a workspace of its own.
  plugin-tests = corePlugins.tests;

  # Oxlint with the anti-slop rules over the web code (web/tools/oxlint/anti-slop).
  web-lint = stithy-web.overrideAttrs {
    buildPhase = ''
      runHook preBuild
      pnpm exec oxlint .
      runHook postBuild
    '';
    installPhase = "touch $out";
  };

  stithyd = mkStithyd { inherit craneLib cargoArtifacts; };
  # What the VM tests run: a debug build on the checks' dependencies, so a check
  # compiles them once (its plugins compile fast all the same: Cranelift is
  # optimized in the dev profile, see Cargo.toml).
  stithyd-dev = mkStithyd {
    inherit craneLib;
    cargoArtifacts = devArtifacts;
    args = devArgs;
  };
  stithyd-static = mkStithyd {
    craneLib = craneLibStatic;
    cargoArtifacts = staticArtifacts;
    args = staticArgs;
  };

  clippy = craneLib.cargoClippy (
    devArgs
    // {
      cargoArtifacts = devArtifacts;
      cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
    }
  );
  tests = craneLib.cargoTest (
    devArgs
    // {
      cargoArtifacts = devArtifacts;
      cargoTestExtraArgs = "--workspace";
      # Integration tests drive real git and tmux.
      nativeCheckInputs = [
        pkgs.git
        pkgs.tmux
        # The terminal tests type line-editing keys; the build's bash has no readline.
        pkgs.bashInteractive
        # A project's .envrc, loaded for its agents.
        pkgs.direnv
      ];
    }
  );
}
