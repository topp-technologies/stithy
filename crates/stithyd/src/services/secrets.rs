//! Encryption of stored credentials (tracker tokens). The key lives in a file
//! in the data directory, not in the database, so a database dump or backup
//! alone doesn't reveal the tokens.
//!
//! A sealed value is `v2.<context>.<nonce and ciphertext>` (both base64): the
//! context (the record it belongs to) is in the clear and authenticated, so
//! a value moved to another record doesn't open, and `stithyd secret-key
//! rotate` can seal every value anew under a new key wherever it is stored
//! (Stithy's tables, a plugin's) without knowing what holds it.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

const PREFIX: &str = "v2.";

/// What [`SecretBox::reseal_text`] did to one text.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resealed {
    /// The text with its sealed values sealed anew, if it had any.
    pub text: Option<String>,
    pub moved: usize,
    /// Values that look sealed but don't open with this key.
    pub unopened: usize,
}

#[derive(Clone)]
pub struct SecretBox {
    cipher: ChaCha20Poly1305,
    /// For secrets derived from the key (`derive`), apart from the cipher's.
    derive_key: [u8; 32],
}

impl SecretBox {
    /// Loads the key from `path`, creating it (mode 0600) on first use.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let key = read_or_create_key(path, || {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
            Ok(key.to_vec())
        })?;
        let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else {
            bail!("{} should hold a 32 byte key", path.display());
        };
        let derive_key = Sha256::new()
            .chain_update(b"stithy derived secrets\0")
            .chain_update(key)
            .finalize()
            .into();
        Ok(Self {
            cipher: ChaCha20Poly1305::new(&Key::from(key)),
            derive_key,
        })
    }

    /// A secret for `context` (e.g. a connection's webhook), the same each
    /// time and for no other context; it changes only with the key file.
    pub fn derive(&self, context: &str) -> String {
        let mut mac = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(&self.derive_key).expect("any key length");
        mac.update(context.as_bytes());
        mac.finalize()
            .into_bytes()
            .iter()
            .take(20)
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Encrypts `plain`, bound to `context` (e.g. the record id) so a sealed
    /// value can't be moved to another record.
    pub fn seal(&self, plain: &str, context: &str) -> anyhow::Result<String> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
        let sealed = self
            .cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plain.as_bytes(),
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("encryption failed"))?;
        let mut out = nonce.to_vec();
        out.extend(sealed);
        Ok(format!("{PREFIX}{}.{}", B64.encode(context), B64.encode(out)))
    }

    pub fn open_sealed(&self, sealed: &str, context: &str) -> anyhow::Result<String> {
        let (sealed_for, raw) = parse(sealed).context("stored secret is malformed")?;
        anyhow::ensure!(
            sealed_for == context.as_bytes(),
            "stored secret belongs to another record"
        );
        self.decrypt(context.as_bytes(), &raw)
    }

    /// The value sealed anew by `to`, for the same context.
    pub fn reseal(&self, sealed: &str, to: &SecretBox) -> anyhow::Result<String> {
        let (context, raw) = parse(sealed).context("stored secret is malformed")?;
        let plain = self.decrypt(&context, &raw)?;
        to.seal(&plain, std::str::from_utf8(&context).context("its context isn't text")?)
    }

    /// Every sealed value in `text` (a column, a JSON document) sealed anew
    /// by `to`; one that doesn't open with this key stays as it is.
    pub fn reseal_text(&self, text: &str, to: &SecretBox) -> Resealed {
        let mut out = Resealed::default();
        let mut rewritten = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(PREFIX) {
            let starts_word = rest[..at].chars().next_back().is_none_or(|c| !is_b64(c) && c != '.');
            let len = PREFIX.len() + sealed_len(&rest[at + PREFIX.len()..]);
            let candidate = &rest[at..at + len];
            rewritten.push_str(&rest[..at]);
            match (starts_word && len > PREFIX.len())
                .then(|| parse(candidate))
                .flatten()
                .map(|_| self.reseal(candidate, to))
            {
                Some(Ok(new)) => {
                    rewritten.push_str(&new);
                    out.moved += 1;
                }
                Some(Err(_)) => {
                    rewritten.push_str(candidate);
                    out.unopened += 1;
                }
                None => rewritten.push_str(candidate),
            }
            rest = &rest[at + len..];
        }
        if out.moved > 0 {
            rewritten.push_str(rest);
            out.text = Some(rewritten);
        }
        out
    }

    fn decrypt(&self, context: &[u8], raw: &[u8]) -> anyhow::Result<String> {
        let (nonce, data) = raw.split_at(12);
        let nonce: [u8; 12] = nonce.try_into().expect("split at 12");
        let plain = self
            .cipher
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: data,
                    aad: context,
                },
            )
            .map_err(|_| anyhow::anyhow!("stored secret can't be decrypted (was the secret key replaced?)"))?;
        String::from_utf8(plain).context("stored secret is not text")
    }
}

fn is_b64(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='
}

/// How long the `<context>.<data>` at the start of `s` is (0 if it isn't one).
fn sealed_len(s: &str) -> usize {
    let first = s.find(|c: char| !is_b64(c)).unwrap_or(s.len());
    if first == 0 || !s[first..].starts_with('.') {
        return 0;
    }
    let second = s[first + 1..].find(|c: char| !is_b64(c)).unwrap_or(s.len() - first - 1);
    if second == 0 { 0 } else { first + 1 + second }
}

/// A sealed value's context and its nonce with the ciphertext.
fn parse(sealed: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    let (context, data) = sealed.strip_prefix(PREFIX)?.split_once('.')?;
    let raw = B64.decode(data).ok().filter(|r| r.len() > 12)?;
    Some((B64.decode(context).ok()?, raw))
}

/// Reads a key file, or creates it (mode 0600) with the key `generate` makes.
pub(crate) fn read_or_create_key(
    path: &Path,
    generate: impl FnOnce() -> anyhow::Result<Vec<u8>>,
) -> anyhow::Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(key) => Ok(key),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let key = generate()?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .with_context(|| format!("creating {}", path.display()))?;
            file.write_all(&key)?;
            Ok(key)
        }
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.key");
        let a = SecretBox::open(&path).unwrap();
        let sealed = a.seal("token", "id-1").unwrap();
        assert!(!sealed.contains("token"));
        // The same key file opens it again; another record id doesn't.
        let b = SecretBox::open(&path).unwrap();
        assert_eq!(b.open_sealed(&sealed, "id-1").unwrap(), "token");
        assert!(b.open_sealed(&sealed, "id-2").is_err());
        // A derived secret stays the same with the key, and differs per context.
        assert_eq!(a.derive("webhook:1"), b.derive("webhook:1"));
        assert_eq!(a.derive("webhook:1").len(), 40);
        assert_ne!(a.derive("webhook:1"), a.derive("webhook:2"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn sealed_values_anywhere_in_a_text_are_sealed_anew_under_another_key() {
        let dir = tempfile::tempdir().unwrap();
        let old = SecretBox::open(&dir.path().join("old.key")).unwrap();
        let new = SecretBox::open(&dir.path().join("new.key")).unwrap();
        let a = old.seal("token-a", "source:1").unwrap();
        let b = old.seal("pass b", "step:p:kind:password").unwrap();
        let foreign = new.seal("not old's", "x").unwrap();
        let text = format!(
            r#"{{"token":"{a}","nodes":[{{"config":{{"password":{{"$sealed":"{b}"}}}}}}],"o":"{foreign}","n":"v2. and v2.x"}}"#
        );
        let done = old.reseal_text(&text, &new);
        assert_eq!((done.moved, done.unopened), (2, 1));
        let text = done.text.unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let a2 = value["token"].as_str().unwrap();
        assert_ne!(a2, a);
        assert_eq!(new.open_sealed(a2, "source:1").unwrap(), "token-a");
        assert!(old.open_sealed(a2, "source:1").is_err());
        let b2 = value["nodes"][0]["config"]["password"]["$sealed"].as_str().unwrap();
        assert_eq!(new.open_sealed(b2, "step:p:kind:password").unwrap(), "pass b");
        assert_eq!(value["o"], foreign.as_str());
        assert_eq!(value["n"], "v2. and v2.x");
        // A text without one is left alone.
        assert_eq!(old.reseal_text("plain v2.", &new), Resealed::default());
    }
}
