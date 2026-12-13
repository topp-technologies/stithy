//! The catalogs this server installs from: the local copy that comes with
//! Stithy (a folder beside the binary), folders the config names, and
//! signed catalogs at an address (the config's, or an organisation's from
//! its plugin rules). What they offer is read when the daemon starts, every
//! few hours, and when someone checks for updates. A catalog at an address
//! is kept in the cache: when it can't be reached, the copy kept is used.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::Serialize;
use sha2::{Digest, Sha256};
use stithy_core::PluginCollectionId;
use stithy_core::catalog::{CatalogEntry, CatalogIndex, EntryKind};
use ts_rs::TS;

/// Where a catalog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Dir(PathBuf),
    Url(String),
}

impl Location {
    /// A config's entry: an `https://` (or `http://`) address, else a folder.
    pub fn parse(s: &str) -> Self {
        if s.starts_with("https://") || s.starts_with("http://") {
            Self::Url(s.trim_end_matches('/').to_owned())
        } else {
            Self::Dir(PathBuf::from(s))
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Dir(p) => p.display().to_string(),
            Self::Url(u) => u.clone(),
        }
    }
}

/// The public key of Stithy's own catalog (base64 of its 32 bytes): a
/// catalog at an address signed by it is trusted everywhere.
pub const OFFICIAL_KEY: &str = "dQir6EXc8/kU4m8tlI+SB64uLy7stI519eYmFD/8+jg=";

/// What a plugin collection's catalog id starts with: `collection-<its id
/// on this server>`, whatever its index says. No other catalog may.
pub const COLLECTION_CATALOG: &str = "collection-";

/// Whether plugins from the catalog `id` are trusted as the plugin policy
/// trusts catalogs (signed, or on this server by its config): a plugin
/// collection's isn't, as anyone who may push to its repository writes it.
pub fn trusted_catalog(id: &str) -> bool {
    !id.starts_with(COLLECTION_CATALOG)
}

/// How often the catalogs are read again, and updates installed.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

/// A catalog as read last.
#[derive(Debug, Clone)]
struct Source {
    location: Location,
    /// Keys it may be signed by besides the official one and the config's.
    keys: Vec<String>,
    /// It came from the plugin rules (an organisation's), not the config.
    ruled: bool,
    /// A plugin collection's catalog: only those who reach the
    /// collection see it.
    collection: Option<PluginCollectionId>,
    index: Option<CatalogIndex>,
    problem: Option<String>,
    checked_at: i64,
}

impl Source {
    fn new(location: Location, keys: Vec<String>, ruled: bool) -> Self {
        Self {
            location,
            keys,
            ruled,
            collection: None,
            index: None,
            problem: None,
            checked_at: 0,
        }
    }
}

/// A catalog, as the marketplace shows it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct CatalogInfo {
    /// Its id (`stithy`); none while it couldn't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<String>,
    pub name: String,
    /// The folder or the address.
    pub location: String,
    /// It is a folder on this server (the local copy, or one the config names).
    pub local: bool,
    pub entries: usize,
    /// Why it couldn't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<String>,
    pub checked_at: i64,
    /// An organisation's, from its plugin policy.
    pub company: bool,
    /// A plugin collection's.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub collection: Option<PluginCollectionId>,
}

#[derive(Clone)]
pub struct Catalogs {
    sources: Arc<RwLock<Vec<Source>>>,
    /// Keys every catalog at an address may be signed by: the official one
    /// and the config's `catalog_keys`.
    trusted: Arc<Vec<String>>,
    /// Where catalogs at an address are kept; none: not kept.
    cache: Option<PathBuf>,
}

impl Catalogs {
    /// The catalogs of the config's `catalogs`, or by default the local copy
    /// found beside the binary.
    pub fn new(locations: Vec<Location>) -> Self {
        Self::with(locations, Vec::new(), None)
    }

    /// With keys trusted besides the official one, and a cache folder.
    pub fn with(locations: Vec<Location>, keys: Vec<String>, cache: Option<PathBuf>) -> Self {
        let mut trusted = vec![OFFICIAL_KEY.to_owned()];
        trusted.extend(keys);
        Self {
            sources: Arc::new(RwLock::new(
                locations
                    .into_iter()
                    .map(|l| Source::new(l, Vec::new(), false))
                    .collect(),
            )),
            trusted: Arc::new(trusted),
            cache,
        }
    }

    /// The catalogs a server uses: the config's when it names any, else the
    /// local copy that comes with this build, if one is found.
    pub fn locations(configured: Option<&[String]>) -> Vec<Location> {
        match configured {
            Some(list) => list.iter().map(|s| Location::parse(s)).collect(),
            None => local_copy().map(Location::Dir).into_iter().collect(),
        }
    }

    /// Uses another catalog too (read at the next refresh).
    pub fn add_location(&self, location: Location) {
        if let Ok(mut s) = self.sources.write()
            && !s.iter().any(|s| s.location == location)
        {
            s.push(Source::new(location, Vec::new(), false));
        }
    }

    /// The catalogs the plugin rules add (an organisation's), each with the
    /// key it is signed by, in place of those they added before. Whether
    /// that changed anything.
    pub fn set_ruled(&self, ruled: Vec<(Location, String)>) -> bool {
        let Ok(mut s) = self.sources.write() else { return false };
        let before: Vec<(Location, Vec<String>)> = s
            .iter()
            .filter(|s| s.ruled)
            .map(|s| (s.location.clone(), s.keys.clone()))
            .collect();
        let after: Vec<(Location, Vec<String>)> = ruled.iter().map(|(l, k)| (l.clone(), vec![k.clone()])).collect();
        if before == after {
            return false;
        }
        s.retain(|s| !s.ruled);
        for (location, key) in ruled {
            if !s.iter().any(|s| s.location == location) {
                s.push(Source::new(location, vec![key], true));
            }
        }
        true
    }

    /// The plugin collections' catalogs (their `stithy-catalog` worktrees),
    /// in place of those set before. Whether that changed anything.
    pub fn set_collections(&self, collections: Vec<(PluginCollectionId, PathBuf)>) -> bool {
        let Ok(mut s) = self.sources.write() else { return false };
        let before: Vec<(PluginCollectionId, Location)> = s
            .iter()
            .filter_map(|s| s.collection.map(|c| (c, s.location.clone())))
            .collect();
        let after: Vec<(PluginCollectionId, Location)> = collections
            .into_iter()
            .map(|(c, dir)| (c, Location::Dir(dir)))
            .collect();
        if before == after {
            return false;
        }
        s.retain(|s| s.collection.is_none());
        for (collection, location) in after {
            let mut source = Source::new(location, Vec::new(), false);
            source.collection = Some(collection);
            s.push(source);
        }
        true
    }

    /// The plugin collection whose catalog `id` is.
    pub fn collection_of(&self, id: &str) -> Option<PluginCollectionId> {
        let c: PluginCollectionId = id.strip_prefix(COLLECTION_CATALOG)?.parse().ok()?;
        self.read(|sources| sources.iter().any(|s| s.collection == Some(c)))
            .then_some(c)
    }

    /// The ids of the collections' catalogs that `reaches` says no to: what
    /// they offer isn't shown or installed for that person.
    pub fn hidden(&self, reaches: impl Fn(PluginCollectionId) -> bool) -> Vec<String> {
        self.read(|sources| {
            sources
                .iter()
                .filter(|s| s.collection.is_some_and(|c| !reaches(c)))
                .filter_map(|s| s.index.as_ref().map(|i| i.id.clone()))
                .collect()
        })
    }

    /// Reads every catalog again.
    pub async fn refresh(&self) {
        self.refresh_where(|_| true).await;
    }

    /// Reads the plugin collections' catalogs again (folders on this server).
    pub async fn refresh_collections(&self) {
        self.refresh_where(|s| s.collection.is_some()).await;
    }

    async fn refresh_where(&self, which: impl Fn(&Source) -> bool) {
        let sources: Vec<Source> = self.read(|s| s.iter().filter(|s| which(s)).cloned().collect());
        let mut read = Vec::new();
        for mut source in sources {
            let keys: Vec<String> = self.trusted.iter().chain(&source.keys).cloned().collect();
            let got = self
                .read_index(&source.location, &keys)
                .await
                .and_then(|(index, problem)| {
                    let index = match (index, source.collection) {
                        (Some(mut index), Some(c)) => {
                            index.id = format!("{COLLECTION_CATALOG}{c}");
                            Some(index)
                        }
                        (Some(index), None) if index.id.starts_with(COLLECTION_CATALOG) => {
                            return Err(format!(
                                "its id “{}” is one of a plugin collection's: they start with {COLLECTION_CATALOG}",
                                index.id
                            ));
                        }
                        (index, _) => index,
                    };
                    Ok((index, problem))
                });
            let (index, problem) = match got {
                Ok(got) => got,
                Err(problem) => {
                    tracing::warn!(catalog = %source.location.describe(), "catalog not read: {problem}");
                    (None, Some(problem))
                }
            };
            source.index = index;
            source.problem = problem;
            source.checked_at = jiff::Timestamp::now().as_second();
            read.push(source);
        }
        // Rules may have changed them meanwhile: what was read replaces what is still there.
        if let Ok(mut s) = self.sources.write() {
            for source in s.iter_mut() {
                if let Some(r) = read.iter().find(|r| r.location == source.location) {
                    source.index.clone_from(&r.index);
                    source.problem.clone_from(&r.problem);
                    source.checked_at = r.checked_at;
                }
            }
        }
    }

    fn read<T>(&self, f: impl FnOnce(&[Source]) -> T) -> T {
        match self.sources.read() {
            Ok(s) => f(&s),
            Err(e) => f(&e.into_inner()),
        }
    }

    pub fn infos(&self) -> Vec<CatalogInfo> {
        self.read(|sources| {
            sources
                .iter()
                .map(|s| CatalogInfo {
                    id: s.index.as_ref().map(|i| i.id.clone()),
                    name: s
                        .index
                        .as_ref()
                        .map_or_else(|| s.location.describe(), |i| i.name.clone()),
                    location: s.location.describe(),
                    local: matches!(s.location, Location::Dir(_)),
                    entries: s.index.as_ref().map_or(0, |i| i.entries.len()),
                    problem: s.problem.clone(),
                    checked_at: s.checked_at,
                    company: s.ruled,
                    collection: s.collection,
                })
                .collect()
        })
    }

    /// Every entry of every catalog read, with its catalog's id; an entry two
    /// catalogs offer comes from the first. A plugin collection's entries
    /// are all kept: who sees which collection differs, and two may offer
    /// the same plugin (a team's own version of it).
    pub fn entries(&self) -> Vec<(String, CatalogEntry)> {
        self.read(|sources| {
            let mut out: Vec<(String, CatalogEntry)> = Vec::new();
            let mut taken: Vec<(EntryKind, String)> = Vec::new();
            for source in sources {
                let Some(index) = &source.index else { continue };
                for entry in &index.entries {
                    let key = (entry.kind, entry.id.clone());
                    if source.collection.is_some() {
                        out.push((index.id.clone(), entry.clone()));
                    } else if !taken.contains(&key) {
                        taken.push(key);
                        out.push((index.id.clone(), entry.clone()));
                    }
                }
            }
            out
        })
    }

    /// The entry of that kind and id in that catalog (none: the first that has it).
    pub fn entry(&self, catalog: Option<&str>, kind: EntryKind, id: &str) -> Option<(String, CatalogEntry)> {
        self.entries()
            .into_iter()
            .filter(|(c, _)| catalog.is_none_or(|want| want == c))
            .find(|(_, e)| e.kind == kind && e.id == id)
    }

    /// A file of a catalog's entry, checked against its SHA-256.
    pub async fn fetch(&self, catalog: &str, file: &str, sha256: &str) -> Result<Vec<u8>, String> {
        let location = self
            .read(|s| {
                s.iter()
                    .find(|s| s.index.as_ref().is_some_and(|i| i.id == catalog))
                    .map(|s| s.location.clone())
            })
            .ok_or_else(|| format!("the catalog “{catalog}” isn't read"))?;
        let sha256 = sha256.to_ascii_lowercase();
        let matches = |bytes: &[u8]| hex(&Sha256::digest(bytes)) == sha256;
        let kept = self.cache.as_ref().map(|c| c.join("files").join(&sha256));
        if let Location::Url(_) = &location
            && let Some(kept) = &kept
            && let Ok(bytes) = tokio::fs::read(kept).await
            && matches(&bytes)
        {
            return Ok(bytes);
        }
        let bytes = match &location {
            Location::Dir(dir) => tokio::fs::read(dir.join(file))
                .await
                .map_err(|e| format!("{file}: {e}"))?,
            Location::Url(url) => get(&format!("{url}/{file}")).await?,
        };
        if !matches(&bytes) {
            return Err(format!("{file} isn't the file the catalog lists (its SHA-256 differs)"));
        }
        if let Location::Url(_) = &location
            && let Some(kept) = kept
        {
            keep(&kept, &bytes).await;
        }
        Ok(bytes)
    }

    /// A catalog's index and, when it was read from the cache, why.
    async fn read_index(
        &self,
        location: &Location,
        keys: &[String],
    ) -> Result<(Option<CatalogIndex>, Option<String>), String> {
        match location {
            Location::Dir(dir) => {
                let bytes = tokio::fs::read(dir.join("index.json"))
                    .await
                    .map_err(|e| format!("{}: {e}", dir.join("index.json").display()))?;
                Ok((Some(CatalogIndex::parse(&bytes)?), None))
            }
            Location::Url(url) => {
                let kept = self.cache.as_ref().map(|c| c.join(cache_name(url)));
                let fetched = async {
                    let index = get(&format!("{url}/index.json")).await?;
                    let sig = get(&format!("{url}/index.json.sig")).await?;
                    Ok::<_, String>((index, sig))
                }
                .await;
                match fetched {
                    Ok((index, sig)) => {
                        let parsed = verified(&index, &sig, keys)?;
                        if let Some(kept) = &kept {
                            keep(&kept.join("index.json"), &index).await;
                            keep(&kept.join("index.json.sig"), &sig).await;
                        }
                        Ok((Some(parsed), None))
                    }
                    Err(unreachable) => {
                        let Some(kept) = kept else { return Err(unreachable) };
                        let (Ok(index), Ok(sig)) = (
                            tokio::fs::read(kept.join("index.json")).await,
                            tokio::fs::read(kept.join("index.json.sig")).await,
                        ) else {
                            return Err(unreachable);
                        };
                        let parsed = verified(&index, &sig, keys)?;
                        Ok((
                            Some(parsed),
                            Some(format!("not reachable ({unreachable}): the copy kept is used")),
                        ))
                    }
                }
            }
        }
    }
}

/// An index whose signature (`index.json.sig`: base64 of an Ed25519
/// signature of the index's SHA-256) is one of `keys`'.
fn verified(index: &[u8], sig: &[u8], keys: &[String]) -> Result<CatalogIndex, String> {
    use base64::Engine as _;
    let signature: [u8; 64] = base64::engine::general_purpose::STANDARD
        .decode(String::from_utf8_lossy(sig).trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or("its signature (index.json.sig) isn't one")?;
    let digest: [u8; 32] = Sha256::digest(index).into();
    if !keys
        .iter()
        .any(|k| crate::services::plugins::package::verify(&digest, &signature, k))
    {
        return Err("it isn't signed by a key this server trusts".into());
    }
    CatalogIndex::parse(index)
}

/// The signature of `index` with `secret`, as `index.json.sig` holds it.
pub fn sign_index(index: &[u8], secret: &ed25519_dalek::SigningKey) -> String {
    use base64::Engine as _;
    use ed25519_dalek::Signer as _;
    let digest: [u8; 32] = Sha256::digest(index).into();
    base64::engine::general_purpose::STANDARD.encode(secret.sign(&digest).to_bytes())
}

/// A catalog's folder in the cache, by its address.
fn cache_name(url: &str) -> String {
    hex(&Sha256::digest(url.as_bytes()))[..32].to_owned()
}

/// Writes a file of the cache, whose folder is made first; a failure only
/// means it isn't kept.
async fn keep(path: &Path, bytes: &[u8]) {
    if let Some(dir) = path.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    if let Err(e) = tokio::fs::write(path, bytes).await {
        tracing::debug!(path = %path.display(), "not kept: {e}");
    }
}

async fn get(url: &str) -> Result<Vec<u8>, String> {
    let response = reqwest::Client::new()
        .get(url)
        .timeout(std::time::Duration::from_secs(60))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(response.bytes().await.map_err(|e| format!("{url}: {e}"))?.to_vec())
}

/// The local copy of the catalog that comes with this build: beside the
/// binary as a package lays it out (`../share/stithy/catalog`, `catalog`),
/// or `target/catalog` for a build in `target/<profile>`.
pub fn local_copy() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    local_copy_near(dir)
}

fn local_copy_near(dir: &Path) -> Option<PathBuf> {
    [
        dir.join("../share/stithy/catalog"),
        dir.join("catalog"),
        dir.join("../catalog"),
    ]
    .into_iter()
    .find(|d| d.join("index.json").is_file())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use stithy_core::catalog::CatalogVersion;

    /// A catalog of one block, served at an address until the server is dropped.
    async fn serve(index: Vec<u8>, sig: String, file: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
        use axum::routing::get as route;
        let app = axum::Router::new()
            .route("/c/index.json", route(move || async move { index }))
            .route("/c/index.json.sig", route(move || async move { sig }))
            .route("/c/b.stithy.json", route(move || async move { file }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/c", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (url, task)
    }

    fn index_of(file: &[u8]) -> Vec<u8> {
        let index = CatalogIndex {
            format: 1,
            id: "acme".into(),
            name: "Acme".into(),
            entries: vec![CatalogEntry {
                id: "b".into(),
                kind: EntryKind::Block,
                name: "B".into(),
                description: String::new(),
                author: None,
                category: None,
                default: false,
                versions: vec![CatalogVersion {
                    version: "1.0.0".into(),
                    file: "b.stithy.json".into(),
                    sha256: hex(&Sha256::digest(file)),
                    manifest: None,
                    needs: Vec::new(),
                    notes: None,
                }],
            }],
        };
        serde_json::to_vec(&index).unwrap()
    }

    #[tokio::test]
    async fn a_catalog_at_an_address_is_read_when_signed_by_a_trusted_key_and_kept_for_when_it_is_away() {
        let secret = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let public = crate::services::plugins::package::public_key(&secret);
        let file = b"{}".to_vec();
        let index = index_of(&file);
        let (url, server) = serve(index.clone(), sign_index(&index, &secret), file.clone()).await;
        let cache = tempfile::tempdir().unwrap();

        // Not a key this server trusts: not read.
        let untrusting = Catalogs::with(vec![Location::parse(&url)], Vec::new(), None);
        untrusting.refresh().await;
        let info = &untrusting.infos()[0];
        assert!(info.id.is_none());
        assert!(
            info.problem.as_deref().unwrap().contains("isn't signed by a key"),
            "{info:?}"
        );

        // Trusted (the config's), it is read and its files fetched.
        let catalogs = Catalogs::with(
            vec![Location::parse(&url)],
            vec![public.clone()],
            Some(cache.path().into()),
        );
        catalogs.refresh().await;
        assert_eq!(catalogs.infos()[0].id.as_deref(), Some("acme"));
        let sha = hex(&Sha256::digest(&file));
        assert_eq!(catalogs.fetch("acme", "b.stithy.json", &sha).await.unwrap(), file);

        // An organisation's catalog (the rules') is trusted with its own key.
        let ruled = Catalogs::with(Vec::new(), Vec::new(), None);
        assert!(ruled.set_ruled(vec![(Location::parse(&url), public.clone())]));
        assert!(
            !ruled.set_ruled(vec![(Location::parse(&url), public)]),
            "nothing changed"
        );
        ruled.refresh().await;
        assert!(ruled.infos()[0].company && ruled.infos()[0].id.is_some());

        // Away, the copy kept is used, and what was fetched comes from the cache.
        server.abort();
        let _ = server.await;
        catalogs.refresh().await;
        let info = &catalogs.infos()[0];
        assert_eq!(info.id.as_deref(), Some("acme"));
        assert!(
            info.problem.as_deref().unwrap().contains("the copy kept is used"),
            "{info:?}"
        );
        assert_eq!(catalogs.fetch("acme", "b.stithy.json", &sha).await.unwrap(), file);
    }
}
