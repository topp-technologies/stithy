//! Catalogs: where plugins, workflows and blocks come from.
//!
//! A catalog is a folder or an address holding `index.json` (this module's
//! [`CatalogIndex`]) and the files its entries name: `.stithy` packages for
//! plugins, `.stithy.json` files for workflows and blocks. A catalog at an
//! address is signed (`index.json.sig`, an Ed25519 signature of the index's
//! bytes); one in a folder is trusted as the folder is.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::plugin::Manifest;

/// The index format this Stithy reads.
pub const CATALOG_FORMAT: u32 = 1;

/// The version of the plugin interface this Stithy offers (the WIT worlds,
/// the API views and apps reach, the manifest). From 1.0 on, a plugin made
/// for `1.x` runs here when `x` is at most [`INTERFACE_MINOR`]; before it,
/// each minor version may break plugins, so `0.x` runs only on `0.x`.
pub const INTERFACE_MAJOR: u32 = 0;
pub const INTERFACE_MINOR: u32 = 1;

/// What a plugin is made for when its manifest doesn't say.
pub const DEFAULT_INTERFACE: &str = "0.1";

/// The official catalog's id: what comes with Stithy.
pub const OFFICIAL: &str = "stithy";

/// A catalog's `index.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CatalogIndex {
    pub format: u32,
    /// Lower case letters, digits and `-`: how installed things remember where
    /// they came from (`stithy` is the official one).
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub entries: Vec<CatalogEntry>,
}

/// What an entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Plugin,
    Workflow,
    Block,
    /// An item of a category a plugin adds (`automation`, by the automations
    /// plugin): `category` says which.
    Item,
}

/// One thing a catalog offers, in each of its versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    /// For a plugin, its manifest's id.
    pub id: String,
    pub kind: EntryKind,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub author: Option<String>,
    /// For an item: the category a plugin adds (`automations/automation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub category: Option<String>,
    /// Part of the default set: a new server installs it.
    #[serde(default)]
    pub default: bool,
    /// Newest first or not: Stithy picks the newest it can run.
    pub versions: Vec<CatalogVersion>,
}

/// One version of an entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct CatalogVersion {
    pub version: String,
    /// Its file, relative to the index.
    pub file: String,
    /// The SHA-256 of the file, hex: a download that differs is refused.
    pub sha256: String,
    /// A plugin's manifest, so what it brings and asks shows before it is
    /// fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub manifest: Option<Manifest>,
    /// A workflow's or block's: the kinds of node of plugins it uses
    /// (`slack/post`), installed with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// What changed, in a line or two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub notes: Option<String>,
}

impl CatalogVersion {
    /// The interface it is made for.
    pub fn interface(&self) -> &str {
        self.manifest
            .as_ref()
            .map_or(DEFAULT_INTERFACE, |m| m.interface.as_str())
    }
}

impl CatalogEntry {
    /// The newest version this Stithy can run, if any.
    pub fn newest(&self) -> Option<&CatalogVersion> {
        self.versions
            .iter()
            .filter(|v| runs_here(v.interface()))
            .max_by(|a, b| compare_versions(&a.version, &b.version))
    }

    /// That version.
    pub fn version(&self, version: &str) -> Option<&CatalogVersion> {
        self.versions.iter().find(|v| v.version == version)
    }
}

impl CatalogIndex {
    /// Read from `index.json`, checked.
    pub fn parse(json: &[u8]) -> Result<Self, String> {
        let index: Self = serde_json::from_slice(json).map_err(|e| format!("index.json: {e}"))?;
        if index.format != CATALOG_FORMAT {
            return Err(format!(
                "the catalog is of format {}, this Stithy reads {CATALOG_FORMAT}",
                index.format
            ));
        }
        if !plain_id(&index.id) {
            return Err(format!(
                "the catalog's id “{}” isn't lower case letters, digits and -",
                index.id
            ));
        }
        for entry in &index.entries {
            if entry.id.is_empty() || entry.versions.is_empty() {
                return Err(format!("the entry “{}” has no id or no versions", entry.name));
            }
            for v in &entry.versions {
                if !relative_file(&v.file) {
                    return Err(format!(
                        "{} {}: “{}” isn't a file beside the index",
                        entry.id, v.version, v.file
                    ));
                }
                if v.sha256.len() != 64 || !v.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("{} {}: its sha256 isn't 64 hex digits", entry.id, v.version));
                }
                if entry.kind == EntryKind::Plugin && v.manifest.as_ref().is_none_or(|m| m.id != entry.id) {
                    return Err(format!(
                        "{} {}: its manifest is missing or of another plugin",
                        entry.id, v.version
                    ));
                }
            }
        }
        Ok(index)
    }

    pub fn entry(&self, kind: EntryKind, id: &str) -> Option<&CatalogEntry> {
        self.entries.iter().find(|e| e.kind == kind && e.id == id)
    }
}

fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A file name beside the index or below it, never above or absolute.
fn relative_file(file: &str) -> bool {
    !file.is_empty()
        && !file.starts_with('/')
        && !file.contains('\\')
        && file
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// A version's numbers: `1.4.2` → `[1, 4, 2]`; what isn't a number (`-beta`)
/// is cut off.
pub fn version_numbers(version: &str) -> Vec<u64> {
    version
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

/// Orders two versions by their numbers (`1.10` after `1.9`).
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (version_numbers(a), version_numbers(b));
    let len = a.len().max(b.len());
    let pad = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..len)
        .map(|i| pad(&a, i).cmp(&pad(&b, i)))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// `to` is a new major version of `from` (`1.4` → `2.0`; before 1.0, a new
/// minor one: `0.4` → `0.5`).
pub fn is_major_step(from: &str, to: &str) -> bool {
    let (a, b) = (version_numbers(from), version_numbers(to));
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    if at(&a, 0) == 0 && at(&b, 0) == 0 {
        at(&b, 1) > at(&a, 1)
    } else {
        at(&b, 0) > at(&a, 0)
    }
}

/// An entry of a catalog as this server sees it: what is installed of it
/// and what newer version it offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Offer {
    /// The catalog's id.
    pub catalog: String,
    pub entry: CatalogEntry,
    /// The version installed here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub installed: Option<String>,
    /// It was removed here with its data kept: installed again, it has it back.
    #[serde(default)]
    pub kept: bool,
    /// A newer version it can run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub update: Option<Update>,
    /// A plugin collection's plugin that can be a person's own: anyone the
    /// collection is for adds it for its people, then turns it on for
    /// themselves.
    #[serde(default)]
    pub for_people: bool,
    /// Added for the collection's people (`installed` is its version).
    #[serde(default)]
    pub added: bool,
    /// Added, and the person looking has it on for themselves.
    #[serde(default)]
    pub on_for_me: bool,
}

/// A newer version of something installed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Update {
    pub version: String,
    /// Why it waits for a person; none: it is installed by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waits: Option<Wait>,
    /// People said "not now" to it.
    #[serde(default)]
    pub skipped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub notes: Option<String>,
}

/// Why an update isn't installed by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Wait {
    /// It asks for more than the installed version was allowed.
    AsksMore,
    /// A new major version: it may change how it works.
    Major,
    /// The organisation pinned the plugin to its version.
    Pinned,
    /// The organisation approves each update.
    Approval,
}

/// A plugin made for `interface` runs on this Stithy.
pub fn runs_here(interface: &str) -> bool {
    let v = version_numbers(interface);
    let minor = v.get(1).copied().unwrap_or(0);
    v.first().copied() == Some(u64::from(INTERFACE_MAJOR))
        && if INTERFACE_MAJOR == 0 {
            minor == u64::from(INTERFACE_MINOR)
        } else {
            minor <= u64::from(INTERFACE_MINOR)
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order_by_their_numbers() {
        assert!(compare_versions("1.10.0", "1.9.3").is_gt());
        assert!(compare_versions("2.0", "2.0.0").is_eq());
        assert!(compare_versions("v1.2.0-beta", "1.2.1").is_lt());
        assert!(is_major_step("1.4.0", "2.0.0"));
        assert!(!is_major_step("1.4.0", "1.9.0"));
        assert!(is_major_step("0.4.0", "0.5.0"));
        assert!(!is_major_step("0.4.0", "0.4.7"));
    }

    #[test]
    fn a_plugin_runs_on_the_interface_it_was_made_for_and_before_1_0_only_there() {
        assert!(runs_here(DEFAULT_INTERFACE));
        assert!(runs_here(&format!("{INTERFACE_MAJOR}.{INTERFACE_MINOR}.3")));
        assert!(!runs_here("1.0"));
        assert!(!runs_here(&format!("0.{}", INTERFACE_MINOR + 1)));
        // Before 1.0 a minor version may break plugins: an older one doesn't run either.
        assert!(!runs_here("0.0"));
    }

    #[test]
    fn an_index_names_only_files_beside_it() {
        let index = |file: &str| {
            format!(
                r#"{{"format":1,"id":"stithy","name":"Stithy","entries":[{{"id":"wf","kind":"workflow","name":"Wf","versions":[{{"version":"1.0.0","file":"{file}","sha256":"{}"}}]}}]}}"#,
                "a".repeat(64)
            )
        };
        assert!(CatalogIndex::parse(index("wf-1.0.0.stithy.json").as_bytes()).is_ok());
        assert!(CatalogIndex::parse(index("../etc/passwd").as_bytes()).is_err());
        assert!(CatalogIndex::parse(index("/etc/passwd").as_bytes()).is_err());
    }
}
