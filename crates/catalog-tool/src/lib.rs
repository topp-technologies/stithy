//! Builds a catalog folder: each plugin packed as `<id>-<version>.stithy`
//! (its manifest, its WebAssembly and its views' files), and `index.json`
//! listing them. A folder that has an index already keeps its other entries.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use stithy_core::catalog::{CATALOG_FORMAT, CatalogEntry, CatalogIndex, CatalogVersion, EntryKind};
use stithy_core::plugin::Manifest;

/// One plugin to put in the catalog.
pub struct Plugin<'a> {
    /// Its manifest as written (`stithy-plugin.toml`).
    pub manifest: &'a str,
    /// Its WebAssembly; empty for views alone.
    pub wasm: &'a [u8],
}

pub struct Options {
    pub out: PathBuf,
    /// Folders of workflows and blocks (`<id>.stithy.json`, the library's
    /// file format), each an entry.
    pub library: Vec<PathBuf>,
    /// Folders of items of categories plugins add:
    /// `<plugin>/<category>/<id>.json`, each `{name, description, …}`.
    pub items: Vec<PathBuf>,
    /// A key made by `stithyd plugin key`: `index.json.sig` is written with
    /// it, for the catalog to be served at an address. None: no signature.
    pub sign: Option<PathBuf>,
    /// Folders of built views (`dist/plugin-views`), each holding
    /// `<plugin>/files.json` and the files it lists.
    pub views: Vec<PathBuf>,
    pub id: String,
    pub name: String,
    /// The plugins are the default set: a new server installs them.
    pub default: bool,
}

/// Plugins of the catalog a new server doesn't install: the demo agent
/// without a terminal is there for the tests and to try the Agent Client
/// Protocol (the tutorial's demo agent is a chat itself).
const NOT_BY_DEFAULT: &[&str] = &["harness-demo-acp"];

/// Packs the plugins into `options.out` and writes its index.
pub fn build(plugins: &[Plugin<'_>], options: &Options) -> Result<CatalogIndex> {
    std::fs::create_dir_all(&options.out).with_context(|| format!("making {}", options.out.display()))?;
    let index_path = options.out.join("index.json");
    let mut index = match std::fs::read(&index_path) {
        Ok(bytes) => CatalogIndex::parse(&bytes).map_err(anyhow::Error::msg)?,
        Err(_) => CatalogIndex {
            format: CATALOG_FORMAT,
            id: options.id.clone(),
            name: options.name.clone(),
            entries: Vec::new(),
        },
    };
    for plugin in plugins {
        let manifest = Manifest::parse(plugin.manifest).map_err(anyhow::Error::msg)?;
        let view = views_of(&manifest, &options.views)?;
        let files: Vec<(&str, &[u8])> = view.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
        let package = if plugin.wasm.is_empty() {
            stithyd::services::plugins::package::pack_views(plugin.manifest, &files)
        } else {
            stithyd::services::plugins::package::pack_with(plugin.manifest, plugin.wasm, &files)
        };
        // Checked as an upload would be.
        stithyd::services::plugins::package::unpack(&package).map_err(|e| anyhow::anyhow!("{}: {e}", manifest.id))?;
        let file = format!("{}-{}.stithy", manifest.id, manifest.version);
        std::fs::write(options.out.join(&file), &package).with_context(|| format!("writing {file}"))?;
        let version = CatalogVersion {
            version: manifest.version.clone(),
            file,
            sha256: hex(&Sha256::digest(&package)),
            manifest: Some(manifest.clone()),
            needs: Vec::new(),
            notes: None,
        };
        match index
            .entries
            .iter_mut()
            .find(|e| e.kind == EntryKind::Plugin && e.id == manifest.id)
        {
            Some(entry) => {
                entry.versions.retain(|v| v.version != version.version);
                entry.versions.push(version);
                entry.name.clone_from(&manifest.name);
                entry.description.clone_from(&manifest.description);
                entry.default = options.default && !NOT_BY_DEFAULT.contains(&manifest.id.as_str());
            }
            None => index.entries.push(CatalogEntry {
                id: manifest.id.clone(),
                kind: EntryKind::Plugin,
                name: manifest.name.clone(),
                description: manifest.description.clone(),
                author: manifest.author.clone(),
                category: None,
                default: options.default && !NOT_BY_DEFAULT.contains(&manifest.id.as_str()),
                versions: vec![version],
            }),
        }
    }
    for dir in &options.library {
        add_library(&mut index, dir, &options.out, options.default)?;
    }
    for dir in &options.items {
        add_items(&mut index, dir, &options.out)?;
    }
    index
        .entries
        .sort_by(|a, b| (a.kind as u8, &a.id).cmp(&(b.kind as u8, &b.id)));
    let bytes = serde_json::to_vec_pretty(&index)?;
    std::fs::write(&index_path, &bytes).context("writing index.json")?;
    let sig_path = options.out.join("index.json.sig");
    match &options.sign {
        Some(key) => {
            let secret = read_key(key)?;
            std::fs::write(&sig_path, stithyd::services::catalogs::sign_index(&bytes, &secret))
                .context("writing index.json.sig")?;
        }
        // A signature of what the index was is of no use.
        None => {
            let _ = std::fs::remove_file(&sig_path);
        }
    }
    Ok(index)
}

/// A secret key as `stithyd plugin key` writes it (base64 of its seed).
pub fn read_key(path: &Path) -> Result<ed25519_dalek::SigningKey> {
    use base64::Engine as _;
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let seed: [u8; 32] = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .with_context(|| format!("{} isn't a key made by `stithyd plugin key`", path.display()))?;
    Ok(ed25519_dalek::SigningKey::from_bytes(&seed))
}

/// Each `<id>.stithy.json` of `dir` as a workflow's or block's entry, with
/// the kinds of node of plugins it needs.
fn add_library(index: &mut CatalogIndex, dir: &Path, out: &Path, default: bool) -> Result<()> {
    use stithyd::services::templates::{EntryFile, Kind, check_format, spec_from_file};
    let Ok(read) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    let mut files: Vec<PathBuf> = read
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".stithy.json"))
        .collect();
    files.sort();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let id = name.trim_end_matches(".stithy.json").to_owned();
        let bytes = std::fs::read(&path).with_context(|| format!("reading {name}"))?;
        let file: EntryFile = serde_json::from_slice(&bytes).with_context(|| format!("{name} isn't a library file"))?;
        check_format(file.stithy_team_library).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
        let spec = spec_from_file(file.kind, &file.spec).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
        let kind = match file.kind {
            Kind::Workflow => EntryKind::Workflow,
            Kind::Block => EntryKind::Block,
        };
        let version_number = "1.0.0".to_owned();
        let out_name = format!("{id}-{version_number}.stithy.json");
        std::fs::write(out.join(&out_name), &bytes).with_context(|| format!("writing {out_name}"))?;
        let version = CatalogVersion {
            version: version_number,
            file: out_name,
            sha256: hex(&Sha256::digest(&bytes)),
            manifest: None,
            needs: spec.plugin_kinds(),
            notes: None,
        };
        index.entries.retain(|e| !(e.kind == kind && e.id == id));
        index.entries.push(CatalogEntry {
            id,
            kind,
            name: file.name,
            description: file.description,
            author: Some("Stithy".into()),
            category: None,
            default,
            versions: vec![version],
        });
    }
    Ok(())
}

/// Each `<plugin>/<category>/<id>.json` of `dir` as an item of that category,
/// needing the kinds of node of plugins its `flow` uses, if it has one.
fn add_items(index: &mut CatalogIndex, dir: &Path, out: &Path) -> Result<()> {
    let sorted = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d)
            .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    for plugin in sorted(dir).into_iter().filter(|p| p.is_dir()) {
        for category in sorted(&plugin).into_iter().filter(|p| p.is_dir()) {
            for path in sorted(&category)
                .into_iter()
                .filter(|p| p.extension().is_some_and(|e| e == "json"))
            {
                let base = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let (plugin_id, category_name) = (base(&plugin), base(&category));
                let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                let item: serde_json::Value =
                    serde_json::from_slice(&bytes).with_context(|| format!("{} isn't JSON", path.display()))?;
                let text = |k: &str| item.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_owned();
                let mut needs: Vec<String> = item
                    .pointer("/flow/nodes")
                    .and_then(|n| n.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|n| n.get("type").and_then(|t| t.as_str()))
                    .filter(|t| t.contains('/'))
                    .map(str::to_owned)
                    .collect();
                needs.sort();
                needs.dedup();
                let out_name = format!("{plugin_id}-{category_name}-{id}-1.0.0.json");
                std::fs::write(out.join(&out_name), &bytes).with_context(|| format!("writing {out_name}"))?;
                index.entries.retain(|e| !(e.kind == EntryKind::Item && e.id == id));
                index.entries.push(CatalogEntry {
                    id,
                    kind: EntryKind::Item,
                    name: text("name"),
                    description: text("description"),
                    author: Some("Stithy".into()),
                    category: Some(format!("{plugin_id}/{category_name}")),
                    default: false,
                    versions: vec![CatalogVersion {
                        version: "1.0.0".into(),
                        file: out_name,
                        sha256: hex(&Sha256::digest(&bytes)),
                        manifest: None,
                        needs,
                        notes: None,
                    }],
                });
            }
        }
    }
    Ok(())
}

/// A plugin's built views, as `view/<name>` files.
fn views_of(manifest: &Manifest, dirs: &[PathBuf]) -> Result<Vec<(String, Vec<u8>)>> {
    if manifest.views.is_empty() {
        return Ok(Vec::new());
    }
    let Some(dir) = dirs
        .iter()
        .map(|d| d.join(&manifest.id))
        .find(|d| d.join("files.json").is_file())
    else {
        bail!(
            "{} has views but no built ones were found (build the web UI first: pnpm -C web build)",
            manifest.id
        );
    };
    let names: Vec<String> = serde_json::from_slice(&std::fs::read(dir.join("files.json"))?)?;
    names
        .into_iter()
        .map(|name| {
            let bytes = std::fs::read(dir.join(&name)).with_context(|| format!("{}: {name}", manifest.id))?;
            Ok((format!("view/{name}"), bytes))
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The folder a Stithy build in `target/<profile>` finds by itself.
pub fn default_out(workspace: &Path) -> PathBuf {
    workspace.join("target/catalog")
}
