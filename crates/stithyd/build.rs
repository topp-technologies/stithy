//! Points rust-embed at the built web UI. `STITHY_WEB_DIST` wins (used by the Nix
//! build); otherwise `web/dist` if it has been built; otherwise a placeholder page
//! so the daemon still compiles without a frontend build.
//!
//! Also writes what a person's runner starts and reads by default: the
//! programs and files of Stithy's own harness plugins, from their manifests
//! (`plugins/*/stithy-plugin.toml`, or `<name>.toml` in `STITHY_PLUGINS_DIST`
//! as the Nix build hands them in).

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=STITHY_WEB_DIST");
    println!("cargo:rerun-if-changed=../../web/dist/index.html");

    let dist = match env::var_os("STITHY_WEB_DIST") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
            let built = manifest.join("../../web/dist");
            if built.join("index.html").is_file() {
                built.canonicalize().unwrap()
            } else {
                let placeholder = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("web-placeholder");
                fs::create_dir_all(&placeholder).unwrap();
                fs::write(
                    placeholder.join("index.html"),
                    "<!doctype html><meta charset=utf-8><title>Stithy</title>\
                     <p>The web UI was not built into this binary. Run <code>pnpm -C web build</code> \
                     and rebuild, or use the Vite dev server.</p>",
                )
                .unwrap();
                placeholder
            }
        }
    };
    println!("cargo:rustc-env=STITHY_WEB_DIST={}", dist.display());
    harness_defaults();
}

fn harness_defaults() {
    println!("cargo:rerun-if-env-changed=STITHY_PLUGINS_DIST");
    let manifests: Vec<PathBuf> = match env::var_os("STITHY_PLUGINS_DIST") {
        Some(dir) => fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default(),
        None => {
            let plugins = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../plugins");
            fs::read_dir(&plugins)
                .map(|d| d.flatten().map(|e| e.path().join("stithy-plugin.toml")).collect())
                .unwrap_or_default()
        }
    };
    let (mut programs, mut files) = (Vec::<String>::new(), Vec::<String>::new());
    let mut paths: Vec<_> = manifests
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "toml") && p.is_file())
        .collect();
    paths.sort();
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let Ok(manifest) = fs::read_to_string(&path).unwrap().parse::<toml::Table>() else {
            continue;
        };
        if manifest.get("harness").and_then(toml::Value::as_bool) != Some(true) {
            continue;
        }
        let list = |key: &str| -> Vec<String> {
            manifest
                .get("permissions")
                .and_then(|p| p.get(key))
                .and_then(toml::Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                .unwrap_or_default()
        };
        // Stithy's own (the demo agents) the runner starts by itself.
        for program in list("programs").into_iter().filter(|p| p != "stithyd") {
            if !programs.contains(&program) {
                programs.push(program);
            }
        }
        for place in list("files") {
            if !files.contains(&place) {
                files.push(place);
            }
        }
    }
    let code = format!(
        "/// The programs of Stithy's harness plugins.\npub const HARNESS_PROGRAMS: &[&str] = &{programs:?};\n\
         /// The places of Stithy's harness plugins.\npub const HARNESS_FILES: &[&str] = &{files:?};\n"
    );
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("harness_defaults.rs"),
        code,
    )
    .unwrap();
}
