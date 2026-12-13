//! Builds the `plugins/` workspace for wasm32-wasip2 and embeds every component it
//! makes: `fixture_*` ones as `FIXTURES` (feature `fixtures`), the rest as `PLUGINS`.
//!
//! `STITHY_PLUGINS_DIST` wins: a folder of already built `.wasm` files (the Nix
//! build makes them in a derivation of their own, offline). Otherwise cargo builds
//! them here, into `target/plugins`, a target folder of its own so the outer build's
//! lock isn't in the way.
//!
//! Plugins of views alone have no WebAssembly: their manifests are
//! `plugins/views/<id>/stithy-plugin.toml` (in a Nix build `views/<id>.toml`
//! beside the components), embedded with no component.

use std::{env, fmt::Write as _, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=STITHY_PLUGINS_DIST");
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());

    let dist = match env::var_os("STITHY_PLUGINS_DIST") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let plugins = manifest.join("../../plugins").canonicalize().unwrap();
            println!("cargo:rerun-if-changed={}", plugins.display());
            println!(
                "cargo:rerun-if-changed={}",
                manifest.join("../plugin-host/wit").display()
            );
            let target = env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| manifest.join("../../target"))
                .join("plugins");
            let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let status = Command::new(cargo)
                .args(["build", "--release", "--target", "wasm32-wasip2", "--manifest-path"])
                .arg(plugins.join("Cargo.toml"))
                .arg("--target-dir")
                .arg(&target)
                // The outer build's flags are for the host target, not for WebAssembly.
                .env_remove("CARGO_ENCODED_RUSTFLAGS")
                .env_remove("RUSTFLAGS")
                .env_remove("CARGO_BUILD_TARGET")
                .status()
                .expect("cargo runs");
            assert!(
                status.success(),
                "building plugins/ for wasm32-wasip2 failed (is the target installed? devenv has it)"
            );
            target.join("wasm32-wasip2/release")
        }
    };

    let mut found: Vec<(String, PathBuf)> = fs::read_dir(&dist)
        .unwrap_or_else(|e| panic!("reading {}: {e}", dist.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "wasm"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))
        .collect();
    found.sort();

    // A built-in's manifest: next to its WebAssembly as `<name>.toml` (the Nix
    // build puts it there), else in its crate (`harness_pi` is plugins/harness-pi).
    let manifest_of = |name: &str| {
        let beside = dist.join(format!("{name}.toml"));
        let in_crate = manifest
            .join("../../plugins")
            .join(name.replace('_', "-"))
            .join("stithy-plugin.toml");
        [beside, in_crate].into_iter().find(|p| p.is_file())
    };
    let list = |fixtures: bool| {
        let mut out = String::new();
        for (name, path) in found.iter().filter(|(n, _)| n.starts_with("fixture_") == fixtures) {
            println!("cargo:rerun-if-changed={}", path.display());
            let toml = match manifest_of(name) {
                Some(toml) => {
                    println!("cargo:rerun-if-changed={}", toml.display());
                    format!("include_str!({:?})", toml.display().to_string())
                }
                None if fixtures => "\"\"".to_owned(),
                None => panic!("the built-in plugin {name} has no stithy-plugin.toml"),
            };
            writeln!(
                out,
                "    Builtin {{ name: {name:?}, wasm: include_bytes!({:?}), manifest: {toml} }},",
                path.display().to_string()
            )
            .unwrap();
        }
        out
    };
    // Plugins of views alone.
    let views_dir = match env::var_os("STITHY_PLUGINS_DIST") {
        Some(_) => dist.join("views"),
        None => manifest.join("../../plugins/views"),
    };
    println!("cargo:rerun-if-changed={}", views_dir.display());
    let mut views: Vec<(String, PathBuf)> = fs::read_dir(&views_dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter_map(|p| {
            let in_dir = p.join("stithy-plugin.toml");
            if in_dir.is_file() {
                return Some((p.file_name()?.to_string_lossy().replace('-', "_"), in_dir));
            }
            (p.extension().is_some_and(|x| x == "toml"))
                .then(|| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))
        })
        .collect();
    views.sort();
    let mut view_list = String::new();
    for (name, toml) in &views {
        println!("cargo:rerun-if-changed={}", toml.display());
        writeln!(
            view_list,
            "    Builtin {{ name: {name:?}, wasm: &[], manifest: include_str!({:?}) }},",
            toml.display().to_string()
        )
        .unwrap();
    }
    let code = format!(
        "/// The built-in plugins.\npub static PLUGINS: &[Builtin] = &[\n{}{}];\n\n\
         /// The plugin host's test plugins.\n#[cfg(feature = \"fixtures\")]\npub static FIXTURES: &[Builtin] = &[\n{}];\n",
        list(false),
        view_list,
        list(true)
    );
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("dist.rs"), code).unwrap();
}
