use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::storage::StorageError;

/// Maximum permitted size (5 MiB) for a single cached album art thumbnail.
pub const MAX_ART_BYTES: usize = 5 * 1024 * 1024;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

    /// Infer a safe image extension from known image magic bytes.
    ///
    /// Returns `None` for unrecognized or non-image payloads so arbitrary blobs
    /// are never persisted or served.
    pub fn detect_extension(bytes: &[u8]) -> Option<&'static str> {
        if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
            Some("png")
        } else if bytes.len() >= 3 && &bytes[..3] == b"\xFF\xD8\xFF" {
            Some("jpg")
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some("webp")
        } else {
            None
        }
    }

    /// Store thumbnail bytes atomically once under `<blake3>.<ext>` and return the hex hash.
    ///
    /// Returns `Ok(None)` when `bytes` is empty, exceeds [`MAX_ART_BYTES`], or does not match
    /// a supported image format (`png`, `jpg`, `webp`).
    pub fn store_bytes(&self, bytes: &[u8]) -> Result<Option<String>, StorageError> {
        if bytes.is_empty() || bytes.len() > MAX_ART_BYTES {
            return Ok(None);
        }
        let Some(ext) = Self::detect_extension(bytes) else {
            return Ok(None);
        };

        let hash = blake3::hash(bytes).to_hex().to_string();

        fs::create_dir_all(&self.art_dir)
            .map_err(|e| StorageError::Io(format!("create art dir failed: {e}")))?;

        let path = self.art_dir.join(format!("{hash}.{ext}"));
        if path.exists() {
            return Ok(Some(hash));
        }

        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .art_dir
            .join(format!("{hash}.{ext}.tmp.{}.{seq}", std::process::id()));

        let write_result = (|| -> Result<(), std::io::Error> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(bytes)?;
            file.flush()?;
            drop(file);
            Ok(())
        })();

        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(StorageError::Io(format!("write temp art file failed: {err}")));
        }

        if let Err(err) = fs::rename(&tmp_path, &path) {
            let _ = fs::remove_file(&tmp_path);
            if path.is_file() || err.kind() == std::io::ErrorKind::AlreadyExists {
                return Ok(Some(hash));
            }
            return Err(StorageError::Io(format!("commit art file failed: {err}")));
        }

        Ok(Some(hash))
    }

    /// Locate a cached album art file by validated BLAKE3 hash.
    pub fn find_path(&self, hash: &str) -> Option<PathBuf> {
        if !Self::is_valid_hash(hash) {
            return None;
        }
        for ext in ["jpg", "png", "webp"] {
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
    fn detects_supported_image_magic_bytes_only() {
        assert_eq!(ArtCache::detect_extension(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(ArtCache::detect_extension(b"\xFF\xD8\xFF\xE0rest"), Some("jpg"));
        assert_eq!(ArtCache::detect_extension(b"RIFF1234WEBPdata"), Some("webp"));
        assert_eq!(ArtCache::detect_extension(b"unknown"), None);
        assert_eq!(ArtCache::detect_extension(b"<svg></svg>"), None);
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
    fn stores_once_atomically_and_rejects_invalid_or_oversized_payloads() {
        let dir = unique_temp_dir("dedup");
        let cache = ArtCache::new(&dir);

        assert_eq!(cache.store_bytes(&[]).unwrap(), None);
        assert_eq!(cache.store_bytes(b"not-an-image").unwrap(), None);

        let mut oversized = b"\x89PNG\r\n\x1a\n".to_vec();
        oversized.resize(MAX_ART_BYTES + 1, 0);
        assert_eq!(cache.store_bytes(&oversized).unwrap(), None);

        let png = b"\x89PNG\r\n\x1a\nfake-image-bytes";
        let hash1 = cache.store_bytes(png).unwrap().expect("hash expected");
        assert!(ArtCache::is_valid_hash(&hash1));

        let path = cache.find_path(&hash1).expect("cached file expected");
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("png"));
        assert_eq!(fs::read(&path).unwrap(), png);

        // Second write with identical bytes returns the same hash and keeps one file (no temp leftovers).
        let hash2 = cache.store_bytes(png).unwrap().expect("hash expected");
        assert_eq!(hash1, hash2);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        // Unrecognized `.bin` files are not served via find_path.
        let bin_hash = "b".repeat(64);
        fs::write(dir.join(format!("{bin_hash}.bin")), b"blob").unwrap();
        assert_eq!(cache.find_path(&bin_hash), None);

        assert_eq!(cache.find_path("not-a-valid-hash"), None);
        assert_eq!(cache.find_path(&format!("../{hash1}")), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
