//! People's pictures, shown in place of their initials: one file per user in
//! the data directory, a PNG, JPEG or WebP of at most [`MAX_AVATAR_BYTES`]
//! (the web UI makes it a small square before sending it).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use stithy_core::UserId;

use super::{ServiceError, ServiceResult};

pub const MAX_AVATAR_BYTES: usize = 256 * 1024;

pub struct Avatars {
    dir: PathBuf,
}

impl Avatars {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("avatars"),
        }
    }

    fn path(&self, user: UserId) -> PathBuf {
        self.dir.join(user.to_string())
    }

    /// What the bytes are, by their first bytes: only pictures a browser shows
    /// as such (never SVG, which may hold scripts).
    pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some("image/png")
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some("image/jpeg")
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some("image/webp")
        } else {
            None
        }
    }

    /// Keeps `bytes` as the user's picture; its version (when it was set, in ms).
    pub async fn set(&self, user: UserId, bytes: &[u8]) -> ServiceResult<i64> {
        if bytes.len() > MAX_AVATAR_BYTES {
            return Err(ServiceError::Invalid(format!(
                "a picture can be at most {} KB",
                MAX_AVATAR_BYTES / 1024
            )));
        }
        if Self::media_type(bytes).is_none() {
            return Err(ServiceError::Invalid("a picture is a PNG, JPEG or WebP image".into()));
        }
        tokio::fs::create_dir_all(&self.dir).await.map_err(internal)?;
        // Whole or not at all: written aside, then put in place.
        let path = self.path(user);
        let part = path.with_extension("part");
        tokio::fs::write(&part, bytes).await.map_err(internal)?;
        tokio::fs::rename(&part, &path).await.map_err(internal)?;
        Ok(version(&path).await.unwrap_or_default())
    }

    pub async fn remove(&self, user: UserId) -> ServiceResult<()> {
        match tokio::fs::remove_file(self.path(user)).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(internal(e)),
        }
    }

    /// The user's picture and its media type.
    pub async fn get(&self, user: UserId) -> ServiceResult<(Vec<u8>, &'static str)> {
        let bytes = match tokio::fs::read(self.path(user)).await {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ServiceError::NotFound),
            Err(e) => return Err(internal(e)),
        };
        let media_type = Self::media_type(&bytes).ok_or(ServiceError::NotFound)?;
        Ok((bytes, media_type))
    }

    /// Who has a picture, with its version.
    pub async fn list(&self) -> ServiceResult<HashMap<UserId, i64>> {
        let mut out = HashMap::new();
        let mut dir = match tokio::fs::read_dir(&self.dir).await {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(internal(e)),
        };
        while let Ok(Some(entry)) = dir.next_entry().await {
            let Some(user) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<uuid::Uuid>().ok())
                .map(UserId)
            else {
                continue;
            };
            if let Some(v) = version(&entry.path()).await {
                out.insert(user, v);
            }
        }
        Ok(out)
    }
}

async fn version(path: &Path) -> Option<i64> {
    let modified = tokio::fs::metadata(path).await.ok()?.modified().ok()?;
    i64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn internal(e: std::io::Error) -> ServiceError {
    ServiceError::Internal(anyhow::Error::new(e).context("keeping a picture"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[tokio::test]
    async fn a_picture_is_kept_listed_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let avatars = Avatars::new(dir.path());
        let user = UserId::new();
        assert!(avatars.list().await.unwrap().is_empty());
        assert!(matches!(avatars.get(user).await, Err(ServiceError::NotFound)));

        let v = avatars.set(user, PNG).await.unwrap();
        assert_eq!(avatars.list().await.unwrap(), HashMap::from([(user, v)]));
        assert_eq!(avatars.get(user).await.unwrap(), (PNG.to_vec(), "image/png"));

        // Not a picture a browser shows safely, or too big: refused.
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script/></svg>";
        assert!(matches!(avatars.set(user, svg).await, Err(ServiceError::Invalid(_))));
        let big = [PNG, &vec![0; MAX_AVATAR_BYTES]].concat();
        assert!(matches!(avatars.set(user, &big).await, Err(ServiceError::Invalid(_))));
        assert_eq!(avatars.get(user).await.unwrap().0, PNG);

        avatars.remove(user).await.unwrap();
        avatars.remove(user).await.unwrap();
        assert!(avatars.list().await.unwrap().is_empty());
    }
}
