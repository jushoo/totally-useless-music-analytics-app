use std::path::PathBuf;

/// Runtime configuration for the TUMAA daemon and local dashboard server.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    /// Loopback interface to bind the localhost HTTP server to.
    pub host: String,
    /// TCP port for the localhost dashboard and JSON API.
    pub port: u16,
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
        Self {
            host: "127.0.0.1".to_string(),
            port: 47321,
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

    /// Full localhost URL for the browser dashboard.
    pub fn dashboard_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }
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
        assert_eq!(cfg.port, 47321);
        assert_eq!(cfg.dashboard_url(), "http://127.0.0.1:47321");
        assert_eq!(cfg.db_path(), cfg.data_dir.join("tumaa.db"));
        assert_eq!(cfg.art_dir(), cfg.data_dir.join("art"));
        assert_eq!(cfg.min_play_secs, 30);
        assert!((cfg.min_play_ratio - 0.5).abs() < f32::EPSILON);
        assert_eq!(cfg.skip_threshold_secs, 15);
        assert_eq!(cfg.min_event_ms, 1_000);
        assert_eq!(cfg.browser_max_duration_secs, Some(900));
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
}
