//! A plugin's package: a `.stithy` file, a gzipped tar with
//! `stithy-plugin.toml`, `plugin.wasm` and, for its views, a `view/` folder;
//! signed, also `stithy-plugin.sig`: an Ed25519 signature of its digest.

use std::io::Read as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signer as _, Verifier as _};
use sha2::{Digest as _, Sha256};
use stithy_core::plugin::Manifest;

/// The signature's file in a package.
pub const SIGNATURE_FILE: &str = "stithy-plugin.sig";

/// The most a package may unpack to.
const MAX_UNPACKED: u64 = 64 << 20;
/// The most its views' files may be together.
const MAX_VIEW: usize = 16 << 20;

pub struct Package {
    pub manifest: Manifest,
    pub wasm: Vec<u8>,
    /// Its views' files, by their path under `view/`.
    pub view: Vec<(String, Vec<u8>)>,
    /// Its SQL migrations, by their path under `migrations/`
    /// (`sqlite/0001_items.sql`, `postgres/0001_items.sql`).
    pub sql: Vec<(String, Vec<u8>)>,
    /// What a signature signs: SHA-256 over its files but the signature.
    pub digest: [u8; 32],
    /// Its signature, if it is signed.
    pub signature: Option<[u8; 64]>,
}

/// The digest of a package's files (path and bytes, by path): what a
/// signature signs.
fn digest_of(files: &mut Files) -> [u8; 32] {
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hash = Sha256::new();
    for (path, bytes) in files.iter() {
        hash.update((path.len() as u64).to_le_bytes());
        hash.update(path.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    hash.finalize().into()
}

/// Files by their path in the package.
type Files = Vec<(String, Vec<u8>)>;

/// A package's files as they are, and its signature file.
fn files_of(bytes: &[u8]) -> Result<(Files, Option<Vec<u8>>), String> {
    let gz = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(gz.take(MAX_UNPACKED));
    let mut files = Vec::new();
    let mut signature = None;
    let entries = archive
        .entries()
        .map_err(|e| format!("not a plugin package (a .stithy file): {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("the package is damaged: {e}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(|e| format!("the package is damaged: {e}"))?;
        let name = path.to_string_lossy().trim_start_matches("./").to_owned();
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|e| format!("the package is damaged: {e}"))?;
        if name == SIGNATURE_FILE {
            signature = Some(buf);
        } else {
            files.push((name, buf));
        }
    }
    Ok((files, signature))
}

/// A signing key's public half, as people pass it around: base64 of its 32 bytes.
pub fn public_key(secret: &ed25519_dalek::SigningKey) -> String {
    B64.encode(secret.verifying_key().to_bytes())
}

/// A short name for a public key: the first and last hex of its SHA-256 ("4F2A…91C0").
pub fn fingerprint(public: &str) -> Option<String> {
    let bytes = B64.decode(public.trim()).ok().filter(|b| b.len() == 32)?;
    let hex: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02X}")).collect();
    Some(format!("{}…{}", &hex[..4], &hex[hex.len() - 4..]))
}

/// Whether `signature` is `public`'s (base64) over `digest`.
pub fn verify(digest: &[u8; 32], signature: &[u8; 64], public: &str) -> bool {
    let Some(key) = B64
        .decode(public.trim())
        .ok()
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .and_then(|b| ed25519_dalek::VerifyingKey::from_bytes(&b).ok())
    else {
        return false;
    };
    key.verify(digest, &ed25519_dalek::Signature::from_bytes(signature))
        .is_ok()
}

/// The package signed with `secret` (a signature it had is replaced).
pub fn sign(bytes: &[u8], secret: &ed25519_dalek::SigningKey) -> Result<Vec<u8>, String> {
    let (mut files, _) = files_of(bytes)?;
    let digest = digest_of(&mut files);
    let signature = B64.encode(secret.sign(&digest).to_bytes());
    files.push((SIGNATURE_FILE.to_owned(), signature.into_bytes()));
    Ok(pack_files(files.iter().map(|(p, b)| (p.as_str(), b.as_slice()))))
}

/// Unpacks a package, or says what is wrong with it.
pub fn unpack(bytes: &[u8]) -> Result<Package, String> {
    let gz = flate2::read::GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(gz.take(MAX_UNPACKED));
    let (mut manifest, mut wasm) = (None, None);
    let mut view: Vec<(String, Vec<u8>)> = Vec::new();
    let mut view_size = 0;
    let mut sql: Vec<(String, Vec<u8>)> = Vec::new();
    let entries = archive
        .entries()
        .map_err(|e| format!("not a plugin package (a .stithy file): {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("the package is damaged: {e}"))?;
        let path = entry.path().map_err(|e| format!("the package is damaged: {e}"))?;
        let name = path.to_string_lossy().trim_start_matches("./").to_owned();
        let mut read = || {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("the package is damaged: {e}"))
                .map(|_| buf)
        };
        match name.as_str() {
            SIGNATURE_FILE => {}
            "stithy-plugin.toml" => {
                let text = String::from_utf8(read()?).map_err(|_| "stithy-plugin.toml isn't UTF-8".to_owned())?;
                manifest = Some(Manifest::parse(&text)?);
            }
            "plugin.wasm" => wasm = Some(read()?),
            other if other.starts_with("migrations/") => {
                let path = other.trim_start_matches("migrations/");
                let good = path
                    .split_once('/')
                    .filter(|(backend, name)| {
                        matches!(*backend, "sqlite" | "postgres")
                            && name.ends_with(".sql")
                            && stithy_core::plugin::view_path(name).is_some()
                            && !name.contains('/')
                    })
                    .is_some();
                if !good {
                    return Err(format!(
                        "{other}: SQL migrations are migrations/sqlite/<name>.sql and migrations/postgres/<name>.sql"
                    ));
                }
                sql.push((path.to_owned(), read()?));
            }
            other => {
                if let Some(path) = other
                    .strip_prefix("view/")
                    .filter(|p| !p.is_empty() && !p.ends_with('/'))
                {
                    let path = stithy_core::plugin::view_path(path)
                        .ok_or_else(|| format!("view/{path} isn't a name a view's file may have"))?
                        .to_owned();
                    let bytes = read()?;
                    view_size += bytes.len();
                    if view_size > MAX_VIEW {
                        return Err(format!("its views' files are over {} MiB", MAX_VIEW >> 20));
                    }
                    view.push((path, bytes));
                }
            }
        }
    }
    if let Some(manifest) = &manifest {
        let has = |backend: &str| sql.iter().any(|(p, _)| p.starts_with(&format!("{backend}/")));
        // Migrations, when it has any, for both backends: the same names in each.
        let names = |backend: &str| {
            let mut names: Vec<&str> = sql
                .iter()
                .filter_map(|(p, _)| p.strip_prefix(backend)?.strip_prefix('/'))
                .collect();
            names.sort_unstable();
            names
        };
        if !sql.is_empty() && !(has("sqlite") && has("postgres") && names("sqlite") == names("postgres")) {
            return Err(
                "SQL migrations come for both backends, with the same names: migrations/sqlite/*.sql and \
                 migrations/postgres/*.sql"
                    .into(),
            );
        }
        if !manifest.sql && !sql.is_empty() {
            return Err("the package has SQL migrations but its manifest doesn't say `sql = true`".into());
        }
        for v in &manifest.views {
            if !view.iter().any(|(path, _)| path == v.entry()) {
                return Err(format!(
                    "the view “{}” opens view/{}, which the package doesn't hold",
                    v.id,
                    v.entry()
                ));
            }
        }
    }
    let (mut files, signature) = files_of(bytes)?;
    let digest = digest_of(&mut files);
    let signature = match signature {
        None => None,
        Some(text) => Some(
            B64.decode(String::from_utf8_lossy(&text).trim())
                .ok()
                .and_then(|b| <[u8; 64]>::try_from(b).ok())
                .ok_or_else(|| format!("{SIGNATURE_FILE} isn't a signature"))?,
        ),
    };
    match (manifest, wasm) {
        (Some(manifest), Some(wasm)) => Ok(Package {
            manifest,
            wasm,
            view,
            sql,
            digest,
            signature,
        }),
        // Views alone run nothing.
        (Some(manifest), None) if manifest.views_only() => Ok(Package {
            manifest,
            wasm: Vec::new(),
            view,
            sql,
            digest,
            signature,
        }),
        (None, _) => Err("the package has no stithy-plugin.toml".into()),
        (_, None) => Err("the package has no plugin.wasm".into()),
    }
}

/// Packs a manifest and its WebAssembly (tests, built-in plugins).
pub fn pack(manifest_toml: &str, wasm: &[u8]) -> Vec<u8> {
    pack_with(manifest_toml, wasm, &[])
}

/// Packs a manifest, its WebAssembly and other files (`view/index.html`).
pub fn pack_with(manifest_toml: &str, wasm: &[u8], files: &[(&str, &[u8])]) -> Vec<u8> {
    let base = [("stithy-plugin.toml", manifest_toml.as_bytes()), ("plugin.wasm", wasm)];
    pack_files(base.into_iter().chain(files.iter().copied()))
}

/// Packs a plugin of views alone: its manifest and its files (`view/…`).
pub fn pack_views(manifest_toml: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let base = [("stithy-plugin.toml", manifest_toml.as_bytes())];
    pack_files(base.into_iter().chain(files.iter().copied()))
}

/// Packs a plugin's folder as it is built: its manifest, `plugin.wasm`,
/// `view/` and `migrations/`; whatever else is in it (sources, a build's
/// output) stays out.
pub fn pack_dir(dir: &std::path::Path) -> Result<Vec<u8>, String> {
    fn walk(
        root: &std::path::Path,
        dir: &std::path::Path,
        out: &mut Vec<(String, Vec<u8>)>,
        size: &mut u64,
    ) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                walk(root, &path, out, size)?;
                continue;
            }
            let name = path
                .strip_prefix(root)
                .map_err(|_| "a file outside the folder".to_owned())?
                .to_string_lossy()
                .replace('\\', "/");
            let wanted = matches!(name.as_str(), "stithy-plugin.toml" | "plugin.wasm")
                || name.starts_with("view/")
                || name.starts_with("migrations/");
            if !wanted {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("{name}: {e}"))?;
            *size += bytes.len() as u64;
            if *size > MAX_UNPACKED {
                return Err(format!("the plugin is larger than {} MiB", MAX_UNPACKED >> 20));
            }
            out.push((name, bytes));
        }
        Ok(())
    }
    let mut files = Vec::new();
    let mut size = 0;
    walk(dir, dir, &mut files, &mut size)?;
    if !files.iter().any(|(n, _)| n == "stithy-plugin.toml") {
        return Err(format!("{} has no stithy-plugin.toml", dir.display()));
    }
    Ok(pack_files(files.iter().map(|(n, b)| (n.as_str(), b.as_slice()))))
}

fn pack_files<'a>(files: impl Iterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(gz);
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        // Writing into memory doesn't fail.
        let _ = builder.append_data(&mut header, name, bytes);
    }
    builder
        .into_inner()
        .and_then(flate2::write::GzEncoder::finish)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_package_verifies_and_a_changed_one_doesnt() {
        let secret = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let public = public_key(&secret);
        let manifest =
            "id = \"x\"\nname = \"X\"\nversion = \"1\"\n\n[[views]]\nid = \"v\"\nname = \"V\"\nplace = \"board\"\n";
        let plain = pack_with(manifest, &[], &[("view/index.html", b"<!doctype html>")]);
        assert_eq!(unpack(&plain).unwrap().signature, None);

        let signed = unpack(&sign(&plain, &secret).unwrap()).unwrap();
        assert!(verify(&signed.digest, &signed.signature.unwrap(), &public));
        assert_eq!(signed.digest, unpack(&plain).unwrap().digest);
        let other = public_key(&ed25519_dalek::SigningKey::from_bytes(&[8; 32]));
        assert!(!verify(&signed.digest, &signed.signature.unwrap(), &other));

        let changed = pack_with(manifest, &[], &[("view/index.html", b"<!doctype html><p>more")]);
        assert_ne!(unpack(&changed).unwrap().digest, signed.digest);
        assert_eq!(fingerprint(&public).unwrap().chars().count(), 9);
    }
}
