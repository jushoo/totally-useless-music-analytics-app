use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use crate::storage::StorageError;

/// Content-addressed local cache for SMTC album art thumbnails.
#[derive(Debug, Clone)]
pub struct ArtCache {
    art_dir: PathBuf,
}

impl ArtCache {
    pub fn new(art_dir: impl Into<PathBuf>) -> Self {
        Self {
            art_dir: art_dir.into(),
        }
    }

    pub fn art_dir(&self) -> &PathBuf {
        &self.art_dir
    }

    /// Return true only for a 64-character lowercase hexadecimal BLAKE3 digest.
    pub fn is_valid_hash(hash: &str) -> bool {
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    /// Infer a safe image extension from common magic bytes.
    pub fn detect_extension(bytes: &[u8]) -> &'static str {
        if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
            "png"
        } else if bytes.len() >= 3 && &bytes[..3] == b"\xFF\xD8\xFF" {
            "jpg"
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            "webp"
        } else {
            "bin"
        }
    }

    /// Store thumbnail bytes once under `<blake3>.<ext>` and return the hex hash.
    pub fn store_bytes(&self, bytes: &[u8]) -> Result<Option<String>, StorageError> {
        if bytes.is_empty() {
            return Ok(None);
        }

        let hash = blake3::hash(bytes).to_hex().to_string();
        let ext = Self::detect_extension(bytes);

        fs::create_dir_all(&self.art_dir)
            .map_err(|e| StorageError::Io(format!("create art dir failed: {e}")))?;

        let path = self.art_dir.join(format!("{hash}.{ext}"));
        if path.exists() {
            return Ok(Some(hash));
        }

        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    let _ = fs::remove_file(&path);
                    return Err(StorageError::Io(format!("write art file failed: {e}")));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(StorageError::Io(format!("open art file failed: {e}")));
            }
        }

        Ok(Some(hash))
    }

    /// Locate a cached album art file by validated BLAKE3 hash.
    pub fn find_path(&self, hash: &str) -> Option<PathBuf> {
        if !Self::is_valid_hash(hash) {
            return None;
        }
        for ext in ["jpg", "png", "webp", "bin"] {
            let candidate = self.art_dir.join(format!("{hash}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("tumaa-art-test-{label}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn detects_magic_byte_extensions() {
        assert_eq!(ArtCache::detect_extension(b"\x89PNG\r\n\x1a\nrest"), "png");
        assert_eq!(ArtCache::detect_extension(b"\xFF\xD8\xFF\xE0rest"), "jpg");
        assert_eq!(ArtCache::detect_extension(b"RIFF1234WEBPdata"), "webp");
        assert_eq!(ArtCache::detect_extension(b"unknown"), "bin");
    }

    #[test]
    fn validates_hashes_strictly() {
        let valid = "0123456789abcdef".repeat(4);
        assert!(ArtCache::is_valid_hash(&valid));
        assert!(!ArtCache::is_valid_hash("../secret"));
        assert!(!ArtCache::is_valid_hash(&valid.to_uppercase()));
        assert!(!ArtCache::is_valid_hash("abcd"));
    }

    #[test]
    fn stores_once_and_rejects_empty_and_invalid_hashes() {
        let dir = unique_temp_dir("dedup");
        let cache = ArtCache::new(&dir);

        assert_eq!(cache.store_bytes(&[]).unwrap(), None);

        let png = b"\x89PNG\r\n\x1a\nfake-image-bytes";
        let hash1 = cache.store_bytes(png).unwrap().expect("hash expected");
        assert!(ArtCache::is_valid_hash(&hash1));

        let path = cache.find_path(&hash1).expect("cached file expected");
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("png"));
        assert_eq!(fs::read(&path).unwrap(), png);

        // Second write with identical bytes returns the same hash and keeps one file.
        let hash2 = cache.store_bytes(png).unwrap().expect("hash expected");
        assert_eq!(hash1, hash2);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        assert_eq!(cache.find_path("not-a-valid-hash"), None);
        assert_eq!(cache.find_path(&format!("../{hash1}")), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
