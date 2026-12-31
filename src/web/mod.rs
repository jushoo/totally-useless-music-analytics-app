use crate::config::AppConfig;

/// Configuration for the local-only HTTP server serving the browser UI and JSON API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebServerConfig {
    pub host: String,
    pub port: u16,
}

impl From<&AppConfig> for WebServerConfig {
    fn from(cfg: &AppConfig) -> Self {
        Self {
            host: cfg.host.clone(),
            port: cfg.port,
        }
    }
}

impl WebServerConfig {
    pub fn bind_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// Planned localhost HTTP routes (wired to `axum` + `rust-embed` in Phase 2).
pub fn describe_routes() -> &'static [(&'static str, &'static str, &'static str)] {
    &[
        ("GET", "/", "Serve embedded web/ dashboard assets"),
        ("GET", "/art/:hash", "Serve cached local album art bytes"),
        ("GET", "/api/health", "Daemon status and schema version"),
        ("GET", "/api/now-playing", "Current active SMTC session state"),
        ("GET", "/api/events/stream", "SSE live update stream"),
        ("GET", "/api/leaderboard", "On-demand ranked tracks, artists, and sources"),
        ("GET", "/api/stats/heatmap", "Daily activity grid and 24-hour clock"),
        ("GET", "/api/stats/skips", "Skip Hall of Shame and zero-skip tracks"),
        ("GET", "/api/stats/loops", "Hyperfixation and repeat-loop detector"),
        ("POST", "/api/tracks/:id/ignore", "Toggle Not Music ignore flag"),
        ("POST", "/api/tracks/merge", "Non-destructively merge duplicate tracks"),
        ("GET", "/api/rules", "List per-app source filtering rules"),
        ("PUT", "/api/rules", "Update per-app source filtering rules"),
        ("POST", "/api/control/pause", "Pause or resume playback tracking"),
        ("GET", "/api/export", "Export local history as JSON or CSV"),
    ]
}

/// Placeholder for starting the Phase 2 `axum` server bound strictly to loopback.
pub fn start_placeholder(config: &WebServerConfig) -> String {
    format!(
        "web server scaffold ready for http://{} ({} planned routes; static assets in web/)",
        config.bind_addr(),
        describe_routes().len()
    )
}
