//! A collection's deploy key: an Ed25519 SSH key in OpenSSH's own format, made
//! here so the server needs no `ssh-keygen`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;

const KIND: &[u8] = b"ssh-ed25519";

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn public_blob(public: &[u8; 32]) -> Vec<u8> {
    let mut blob = Vec::new();
    put(&mut blob, KIND);
    put(&mut blob, public);
    blob
}

/// A new key: the private key file's text (`-----BEGIN OPENSSH PRIVATE KEY-----`)
/// and the public line (`ssh-ed25519 AAAA… <comment>`).
pub fn new_key(comment: &str) -> anyhow::Result<(String, String)> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let mut check = [0u8; 4];
    getrandom::fill(&mut check).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(encode(&seed, check, comment))
}

fn encode(seed: &[u8; 32], check: [u8; 4], comment: &str) -> (String, String) {
    let public = ed25519_dalek::SigningKey::from_bytes(seed).verifying_key().to_bytes();
    let blob = public_blob(&public);

    // The private part: a check number twice, the key, its comment, padded to 8.
    let mut private = Vec::new();
    private.extend_from_slice(&check);
    private.extend_from_slice(&check);
    put(&mut private, KIND);
    put(&mut private, &public);
    let mut pair = seed.to_vec();
    pair.extend_from_slice(&public);
    put(&mut private, &pair);
    put(&mut private, comment.as_bytes());
    let mut pad = 1u8;
    while private.len() % 8 != 0 {
        private.push(pad);
        pad += 1;
    }

    let mut file = b"openssh-key-v1\0".to_vec();
    put(&mut file, b"none");
    put(&mut file, b"none");
    put(&mut file, b"");
    file.extend_from_slice(&1u32.to_be_bytes());
    put(&mut file, &blob);
    put(&mut file, &private);

    let body = B64.encode(&file);
    let mut pem = String::from("-----BEGIN OPENSSH PRIVATE KEY-----\n");
    for line in body.as_bytes().chunks(70) {
        pem.push_str(&String::from_utf8_lossy(line));
        pem.push('\n');
    }
    pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");
    (pem, format!("ssh-ed25519 {} {comment}", B64.encode(&blob)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn ssh_reads_the_key_and_derives_the_same_public_one() {
        let (private, public) = encode(&[7u8; 32], [1, 2, 3, 4], "stithy collection");
        assert!(public.starts_with("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI"), "{public}");
        let Ok(keygen) = which("ssh-keygen") else { return };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key");
        std::fs::write(&file, private).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let out = std::process::Command::new(keygen)
            .arg("-y")
            .arg("-f")
            .arg(&file)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let derived = String::from_utf8_lossy(&out.stdout);
        assert_eq!(derived.split_whitespace().nth(1), public.split_whitespace().nth(1));
    }

    fn which(name: &str) -> Result<std::path::PathBuf, ()> {
        std::env::var_os("PATH")
            .and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|f| f.is_file()))
            .ok_or(())
    }
}
