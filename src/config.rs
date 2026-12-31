use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static PORT_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Runtime configuration for the TUMAA daemon and local dashboard server.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    /// Loopback interface to bind the localhost HTTP server to.
    pub host: String,
    /// TCP port for the localhost dashboard and JSON API.
    pub port: u16,
    /// True when the port was explicitly chosen via `TUMAA_PORT` or `--port`.
    pub port_explicit: bool,
    /// Directory where the SQLite database and cached album art live.
    pub data_dir: PathBuf,
    /// Minimum active listening duration (seconds) to count a play regardless of track length.
    pub min_play_secs: u64,
    /// Minimum fraction of track duration (0.0..=1.0) to count a play on shorter tracks.
    pub min_play_ratio: f32,
    /// Plays shorter than this (seconds) when abandoned are recorded as skips.
    pub skip_threshold_secs: u64,
    /// Sessions shorter than this (milliseconds) are dropped as accidental blips.
    pub min_event_ms: u64,
    /// Optional cap (seconds) for browser media items to filter long video essays.
    pub browser_max_duration_secs: Option<u64>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let (port, port_explicit) = resolve_port(std::env::var_os("TUMAA_PORT"));
        Self {
            host: "127.0.0.1".to_string(),
            port,
            port_explicit,
            data_dir: default_data_dir(),
            min_play_secs: 30,
            min_play_ratio: 0.5,
            skip_threshold_secs: 15,
            min_event_ms: 1_000,
            browser_max_duration_secs: Some(900),
        }
    }
}

impl AppConfig {
    /// Path to the local SQLite event database.
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("tumaa.db")
    }

    /// Directory for content-addressed cached album art files.
    pub fn art_dir(&self) -> PathBuf {
        self.data_dir.join("art")
    }

    /// Path to the runtime port file written while the daemon is listening.
    pub fn runtime_port_path(&self) -> PathBuf {
        self.data_dir.join("runtime.port")
    }

    /// Full localhost URL for the browser dashboard.
    pub fn dashboard_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }
}

/// Persist the daemon's active loopback TCP port atomically as plain ASCII digits.
pub fn write_runtime_port(path: &Path, port: u16) -> std::io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing to overwrite symlink runtime.port",
        ));
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let seq = PORT_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!("runtime.port.tmp.{}.{seq}", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(port.to_string().as_bytes())?;
        file.flush()?;
        drop(file);
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Read and validate the daemon's active loopback port from `runtime.port` (bounded, no symlinks).
pub fn read_runtime_port(path: &Path) -> Option<u16> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut raw = String::new();
    file.take(16).read_to_string(&mut raw).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match trimmed.parse::<u16>() {
        Ok(port) if port > 0 => Some(port),
        _ => None,
    }
}

/// Best-effort removal of `runtime.port` on daemon shutdown.
pub fn remove_runtime_port(path: &Path) {
    let _ = fs::remove_file(path);
}

fn resolve_port(override_port: Option<std::ffi::OsString>) -> (u16, bool) {
    if let Some(raw) = override_port
        && let Ok(parsed) = raw.to_string_lossy().trim().parse::<u16>()
        && parsed > 0
    {
        return (parsed, true);
    }
    (8742, false)
}

fn default_data_dir() -> PathBuf {
    resolve_data_dir(
        std::env::var_os("TUMAA_DATA_DIR"),
        std::env::var_os("APPDATA"),
    )
}

fn resolve_data_dir(
    override_dir: Option<std::ffi::OsString>,
    appdata: Option<std::ffi::OsString>,
) -> PathBuf {
    if let Some(dir) = override_dir
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(appdata) = appdata
        && !appdata.is_empty()
    {
        return PathBuf::from(appdata).join("tumaa");
    }
    PathBuf::from("./.tumaa-data")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn default_config_binds_loopback_and_derives_paths() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.host, "127.0.0.1");
        assert_eq!(cfg.port, 8742);
        assert!(!cfg.port_explicit);
        assert_eq!(cfg.dashboard_url(), "http://127.0.0.1:8742");
        assert_eq!(cfg.db_path(), cfg.data_dir.join("tumaa.db"));
        assert_eq!(cfg.art_dir(), cfg.data_dir.join("art"));
        assert_eq!(cfg.runtime_port_path(), cfg.data_dir.join("runtime.port"));
        assert_eq!(cfg.min_play_secs, 30);
        assert!((cfg.min_play_ratio - 0.5).abs() < f32::EPSILON);
        assert_eq!(cfg.skip_threshold_secs, 15);
        assert_eq!(cfg.min_event_ms, 1_000);
        assert_eq!(cfg.browser_max_duration_secs, Some(900));
    }

    #[test]
    fn resolves_port_override_or_default() {
        assert_eq!(resolve_port(None), (8742, false));
        assert_eq!(resolve_port(Some(OsString::from(""))), (8742, false));
        assert_eq!(resolve_port(Some(OsString::from("0"))), (8742, false));
        assert_eq!(resolve_port(Some(OsString::from("abc"))), (8742, false));
        assert_eq!(resolve_port(Some(OsString::from("9001"))), (9001, true));
    }

    #[test]
    fn data_dir_prefers_override_then_appdata_then_fallback() {
        assert_eq!(
            resolve_data_dir(Some(OsString::from("custom")), Some(OsString::from("C:\\AppData"))),
            PathBuf::from("custom")
        );
        assert_eq!(
            resolve_data_dir(Some(OsString::from("")), Some(OsString::from("C:\\AppData"))),
            PathBuf::from("C:\\AppData").join("tumaa")
        );
        assert_eq!(
            resolve_data_dir(None, None),
            PathBuf::from("./.tumaa-data")
        );
    }

    #[test]
    fn reads_writes_and_validates_runtime_port_file() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tumaa-port-test-{}-{nanos}",
            std::process::id()
        ));
        let path = dir.join("runtime.port");

        assert_eq!(read_runtime_port(&path), None);

        write_runtime_port(&path, 8743).unwrap();
        assert_eq!(read_runtime_port(&path), Some(8743));

        fs::write(&path, "0").unwrap();
        assert_eq!(read_runtime_port(&path), None);

        fs::write(&path, "http://evil.example").unwrap();
        assert_eq!(read_runtime_port(&path), None);

        fs::write(&path, "+8742").unwrap();
        assert_eq!(read_runtime_port(&path), None);

        remove_runtime_port(&path);
        assert_eq!(read_runtime_port(&path), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
