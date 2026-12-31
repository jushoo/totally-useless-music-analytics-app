use std::convert::Infallible;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast, watch};
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::error;

/// Maximum number of concurrent `/api/events/stream` SSE clients.
pub const MAX_SSE_CLIENTS: usize = 32;

const CSP_HEADER: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

use crate::analytics::{LeaderboardQuery, RankBy, TimeRange};
use crate::config::AppConfig;
use crate::model::{PlayOutcome, PlaybackStatus};
use crate::storage::art::ArtCache;
use crate::storage::sqlite::SqliteStore;

#[derive(RustEmbed)]
#[folder = "web/"]
struct WebAssets;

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

/// Live playback state exposed over `/api/now-playing` and SSE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NowPlayingState {
    pub source_app: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub status: PlaybackStatus,
    pub duration_ms: Option<u64>,
    pub position_ms: Option<u64>,
    pub listened_ms: u64,
    pub art_hash: Option<String>,
    pub updated_at_unix: i64,
}

/// Live event pushed over `/api/events/stream` (SSE).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveEvent {
    NowPlaying {
        state: Option<NowPlayingState>,
    },
    SessionRecorded {
        event_id: i64,
        track_id: i64,
        title: String,
        artist: String,
        outcome: PlayOutcome,
        listened_ms: u64,
    },
    Resync,
}

/// Shared runtime state passed into Axum handlers.
pub struct AppState {
    pub store: Arc<Mutex<SqliteStore>>,
    pub art_cache: ArtCache,
    pub started_at: Instant,
    pub tracking_paused: Arc<AtomicBool>,
    pub now_playing_rx: watch::Receiver<Option<NowPlayingState>>,
    pub events_tx: broadcast::Sender<LiveEvent>,
    pub bound_port: Option<u16>,
    pub sse_permits: Arc<Semaphore>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    schema_version: u32,
    uptime_secs: u64,
    tracking_paused: bool,
    events_logged: u64,
}

#[derive(Debug, Serialize)]
struct NowPlayingResponse {
    now_playing: Option<NowPlayingState>,
    tracking_paused: bool,
}

#[derive(Debug, Deserialize)]
struct LeaderboardParams {
    range: Option<String>,
    rank_by: Option<String>,
    limit: Option<usize>,
    source: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RecentParams {
    limit: Option<usize>,
}

/// Planned and active localhost HTTP routes.
pub fn describe_routes() -> &'static [(&'static str, &'static str, &'static str)] {
    &[
        ("GET", "/", "Serve embedded web/ dashboard assets"),
        ("GET", "/art/:hash", "Serve cached local album art bytes"),
        ("GET", "/api/health", "Daemon status and schema version"),
        ("GET", "/api/now-playing", "Current active SMTC session state"),
        ("GET", "/api/events/stream", "SSE live update stream"),
        ("GET", "/api/leaderboard", "On-demand ranked tracks, artists, and sources"),
        ("GET", "/api/recent", "Most recent non-ignored listening events"),
        ("GET", "/api/stats/heatmap", "Daily activity grid and 24-hour clock (planned)"),
        ("GET", "/api/stats/skips", "Skip Hall of Shame and zero-skip tracks (planned)"),
        ("GET", "/api/stats/loops", "Hyperfixation and repeat-loop detector (planned)"),
        ("POST", "/api/tracks/:id/ignore", "Toggle Not Music ignore flag (planned)"),
        ("POST", "/api/tracks/merge", "Non-destructively merge duplicate tracks (planned)"),
        ("GET", "/api/rules", "List per-app source filtering rules (planned)"),
        ("PUT", "/api/rules", "Update per-app source filtering rules (planned)"),
        ("POST", "/api/control/pause", "Pause or resume playback tracking (planned)"),
        ("GET", "/api/export", "Export local history as JSON or CSV (planned)"),
    ]
}

/// Build the Axum router serving embedded dashboard assets and local JSON/SSE endpoints.
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index_handler))
        .route("/art/:hash", get(art_handler))
        .route("/api/health", get(health_handler))
        .route("/api/now-playing", get(now_playing_handler))
        .route("/api/events/stream", get(events_stream_handler))
        .route("/api/leaderboard", get(leaderboard_handler))
        .route("/api/recent", get(recent_handler))
        .fallback(static_asset_handler)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .with_state(state)
}

async fn security_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();

    let host_ok = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| is_allowed_loopback_host(raw, state.bound_port));
    if !host_ok {
        return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
    }

    if let Some(origin_val) = headers.get(header::ORIGIN) {
        let origin_ok = origin_val
            .to_str()
            .ok()
            .is_some_and(|raw| is_allowed_origin(raw, state.bound_port));
        if !origin_ok {
            return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
        }
    }

    if let Some(fetch_site) = headers.get("sec-fetch-site") {
        let site_ok = fetch_site
            .to_str()
            .ok()
            .is_some_and(|raw| matches!(raw, "same-origin" | "none"));
        if !site_ok {
            return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
        }
    }

    with_security_headers(next.run(req).await)
}

fn with_security_headers(mut resp: Response) -> Response {
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP_HEADER),
    );
    resp
}

fn is_allowed_loopback_host(raw: &str, bound_port: Option<u16>) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('@') {
        return false;
    }

    let (host, port) = if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return false;
        };
        if ipv6 != "::1" {
            return false;
        }
        if after.is_empty() {
            (ipv6, None)
        } else if let Some(port_str) = after.strip_prefix(':') {
            let Ok(p) = port_str.parse::<u16>() else {
                return false;
            };
            (ipv6, Some(p))
        } else {
            return false;
        }
    } else if let Some((h, port_str)) = trimmed.rsplit_once(':') {
        let Ok(p) = port_str.parse::<u16>() else {
            return false;
        };
        (h, Some(p))
    } else {
        (trimmed, None)
    };

    let host_ok = host.eq_ignore_ascii_case("127.0.0.1")
        || host.eq_ignore_ascii_case("localhost")
        || host == "::1";
    if !host_ok {
        return false;
    }

    match (port, bound_port) {
        (Some(p), Some(expected)) => p == expected,
        (Some(p), None) => p > 0,
        (None, Some(80)) => true,
        (None, Some(_)) => false,
        (None, None) => true,
    }
}

fn is_allowed_origin(raw: &str, bound_port: Option<u16>) -> bool {
    let Some(host_part) = raw.trim().strip_prefix("http://") else {
        return false;
    };
    is_allowed_loopback_host(host_part, bound_port)
}

/// Bind a loopback listener for `config.host:config.port`, optionally falling back to a nearby
/// free port (or an OS-assigned ephemeral port) when the preferred port is occupied or blocked.
pub async fn bind_listener(
    config: &WebServerConfig,
    allow_fallback: bool,
) -> Result<(TcpListener, std::net::SocketAddr), std::io::Error> {
    let host = config.host.as_str();
    match TcpListener::bind((host, config.port)).await {
        Ok(listener) => {
            let addr = listener.local_addr()?;
            return Ok((listener, addr));
        }
        Err(err) if allow_fallback && is_retryable_bind_error(&err) => {}
        Err(err) => return Err(err),
    }

    for offset in 1..=20u16 {
        let Some(candidate) = config.port.checked_add(offset) else {
            break;
        };
        if candidate == 0 {
            continue;
        }
        if let Ok(listener) = TcpListener::bind((host, candidate)).await {
            let addr = listener.local_addr()?;
            return Ok((listener, addr));
        }
    }

    let listener = TcpListener::bind((host, 0)).await?;
    let addr = listener.local_addr()?;
    Ok((listener, addr))
}

fn is_retryable_bind_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
    )
}

/// Serve the dashboard router on an already-bound listener until `shutdown` resolves.
pub async fn serve_listener<F>(
    listener: TcpListener,
    state: Arc<AppState>,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()> + Send + 'static,
{
    let router = build_router(state);
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await
}

/// Bind strictly to `config.host:config.port` and serve until `shutdown` resolves.
pub async fn serve<F>(
    config: &WebServerConfig,
    state: Arc<AppState>,
    shutdown: F,
) -> Result<(), std::io::Error>
where
    F: Future<Output = ()> + Send + 'static,
{
    let (listener, _) = bind_listener(config, false).await?;
    serve_listener(listener, state, shutdown).await
}

async fn index_handler() -> Response {
    serve_embedded("index.html")
}

async fn static_asset_handler(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    if raw.is_empty() {
        return serve_embedded("index.html");
    }
    if raw.starts_with("api/") || raw.starts_with("art/") || raw.contains("..") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    serve_embedded(raw)
}

fn serve_embedded(path: &str) -> Response {
    match WebAssets::get(path) {
        Some(asset) => {
            let mime = content_type_for_path(path);
            let mut resp = Response::new(axum::body::Body::from(asset.data.into_owned()));
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-cache"),
            );
            resp
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn art_handler(
    AxumPath(hash): AxumPath<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !ArtCache::is_valid_hash(&hash) {
        return (StatusCode::BAD_REQUEST, "invalid art hash").into_response();
    }

    let Some(path) = state.art_cache.find_path(&hash) else {
        return (StatusCode::NOT_FOUND, "art not found").into_response();
    };

    let read_path = path.clone();
    let bytes = match tokio::task::spawn_blocking(move || {
        let meta = std::fs::metadata(&read_path)?;
        if meta.len() > crate::storage::art::MAX_ART_BYTES as u64 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "art file exceeds max size",
            ));
        }
        std::fs::read(&read_path)
    })
    .await
    {
        Ok(Ok(b)) => b,
        _ => return (StatusCode::NOT_FOUND, "art not found").into_response(),
    };

    let mime = content_type_for_art(&path);
    let mut resp = Response::new(axum::body::Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    resp
}

async fn health_handler(State(state): State<Arc<AppState>>) -> Response {
    let store = state.store.clone();
    let count_res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard.count_events().map_err(|e| e.to_string())
    })
    .await;

    let events_logged = match count_res {
        Ok(Ok(n)) => n,
        Ok(Err(err)) => {
            error!("health query failed: {err}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response();
        }
        Err(err) => {
            error!("health worker join failed: {err}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response();
        }
    };

    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        schema_version: 1,
        uptime_secs: state.started_at.elapsed().as_secs(),
        tracking_paused: state.tracking_paused.load(Ordering::Acquire),
        events_logged,
    })
    .into_response()
}

async fn now_playing_handler(State(state): State<Arc<AppState>>) -> Json<NowPlayingResponse> {
    Json(NowPlayingResponse {
        now_playing: state.now_playing_rx.borrow().clone(),
        tracking_paused: state.tracking_paused.load(Ordering::Acquire),
    })
}

async fn events_stream_handler(State(state): State<Arc<AppState>>) -> Response {
    let Ok(permit) = state.sse_permits.clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            "too many live stream connections",
        )
            .into_response();
    };

    let initial_event = LiveEvent::NowPlaying {
        state: state.now_playing_rx.borrow().clone(),
    };
    let initial = tokio_stream::once(Ok::<Event, Infallible>(encode_sse_event(&initial_event)));

    let updates = BroadcastStream::new(state.events_tx.subscribe()).filter_map(move |msg| {
        let _keep_alive = &permit;
        match msg {
            Ok(ev) => Some(Ok::<Event, Infallible>(encode_sse_event(&ev))),
            Err(BroadcastStreamRecvError::Lagged(_)) => {
                Some(Ok(encode_sse_event(&LiveEvent::Resync)))
            }
        }
    });

    Sse::new(initial.chain(updates))
        .keep_alive(KeepAlive::default())
        .into_response()
}

fn encode_sse_event(ev: &LiveEvent) -> Event {
    let data = serde_json::to_string(ev).unwrap_or_else(|_| "{}".to_string());
    Event::default().data(data)
}

async fn leaderboard_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<LeaderboardParams>,
) -> Response {
    let query = parse_leaderboard_query(params);
    let now_unix = unix_now();
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard
            .query_analytics(&query, now_unix)
            .map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(summary)) => Json(summary).into_response(),
        Ok(Err(err)) => {
            error!("leaderboard query failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("leaderboard worker join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn recent_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<RecentParams>,
) -> Response {
    let limit = params.limit.unwrap_or(20).clamp(1, 100);
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard.list_recent_play_rows(limit).map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(rows)) => Json(rows).into_response(),
        Ok(Err(err)) => {
            error!("recent query failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("recent worker join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

fn parse_leaderboard_query(params: LeaderboardParams) -> LeaderboardQuery {
    let range = match params.range.as_deref() {
        Some("today") => TimeRange::Today,
        Some("7d") | Some("last_7_days") => TimeRange::Last7Days,
        Some("30d") | Some("last_30_days") => TimeRange::Last30Days,
        Some("all") | Some("all_time") => TimeRange::AllTime,
        Some("custom") => match (params.start, params.end) {
            (Some(start_unix), Some(end_unix)) if end_unix >= start_unix => TimeRange::Custom {
                start_unix,
                end_unix,
            },
            _ => TimeRange::Last7Days,
        },
        _ => TimeRange::Last7Days,
    };

    let rank_by = match params.rank_by.as_deref() {
        Some("duration") | Some("duration_ms") | Some("time") => RankBy::DurationMs,
        _ => RankBy::Plays,
    };

    let limit = params.limit.unwrap_or(10).clamp(1, 50);
    let source_app = params
        .source
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));

    LeaderboardQuery {
        range,
        rank_by,
        limit,
        source_app,
    }
}

fn content_type_for_path(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn content_type_for_art(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::path::PathBuf;

    use crate::tracker::CompletedSession;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("tumaa-web-test-{label}-{}-{nanos}", std::process::id()))
    }

    async fn spawn_test_server(
        store: SqliteStore,
        art_cache: ArtCache,
        sse_limit: usize,
    ) -> (std::net::SocketAddr, tokio::sync::oneshot::Sender<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (_np_tx, np_rx) = watch::channel(None);
        let (ev_tx, _ev_rx) = broadcast::channel(16);
        let state = Arc::new(AppState {
            store: Arc::new(Mutex::new(store)),
            art_cache,
            started_at: Instant::now(),
            tracking_paused: Arc::new(AtomicBool::new(false)),
            now_playing_rx: np_rx,
            events_tx: ev_tx,
            bound_port: Some(addr.port()),
            sse_permits: Arc::new(Semaphore::new(sse_limit)),
        });

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let router = build_router(state);

        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        (addr, shutdown_tx)
    }

    async fn raw_get_with_headers(
        addr: std::net::SocketAddr,
        target: &str,
        extra_headers: &[(&str, &str)],
        host_override: Option<&str>,
    ) -> (u16, String, Vec<u8>) {
        let default_host = format!("127.0.0.1:{}", addr.port());
        let host = host_override.unwrap_or(&default_host);
        let mut req = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n");
        for (k, v) in extra_headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("Connection: close\r\n\r\n");

        let buf = tokio::task::spawn_blocking(move || {
            let mut stream = std::net::TcpStream::connect(addr).unwrap();
            stream.write_all(req.as_bytes()).unwrap();
            let mut out = Vec::new();
            stream.read_to_end(&mut out).unwrap();
            out
        })
        .await
        .unwrap();

        let split = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP header separator");
        let headers = String::from_utf8_lossy(&buf[..split]).to_string();
        let body = buf[split + 4..].to_vec();
        let status = headers
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        (status, headers, body)
    }

    async fn raw_get(addr: std::net::SocketAddr, target: &str) -> (u16, String, Vec<u8>) {
        raw_get_with_headers(addr, target, &[], None).await
    }

    #[tokio::test]
    async fn serves_dashboard_health_leaderboard_and_art_safely() {
        let dir = unique_temp_dir("routes");
        let art_cache = ArtCache::new(&dir);
        let png = b"\x89PNG\r\n\x1a\ntest-cover";
        let hash = art_cache.store_bytes(png).unwrap().unwrap();

        let mut store = SqliteStore::open_in_memory().unwrap();
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Nights".to_string(),
                raw_artist: "Frank Ocean".to_string(),
                raw_album: Some("Blonde".to_string()),
                art_hash: Some(hash.clone()),
                started_at_unix: 100,
                ended_at_unix: 300,
                listened_ms: 200_000,
                track_duration_ms: Some(307_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();

        let (addr, shutdown) = spawn_test_server(store, art_cache, MAX_SSE_CLIENTS).await;

        let (status, headers, body) = raw_get(addr, "/").await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("text/html"));
        assert!(String::from_utf8_lossy(&body).contains("TUMAA"));

        let (status, _headers, body) = raw_get(addr, "/api/health").await;
        assert_eq!(status, 200);
        let health_json = String::from_utf8_lossy(&body);
        assert!(health_json.contains("\"status\":\"ok\""));
        assert!(health_json.contains("\"events_logged\":1"));

        let (status, _headers, body) = raw_get(addr, "/api/leaderboard?range=all&rank_by=plays").await;
        assert_eq!(status, 200);
        let lb_json = String::from_utf8_lossy(&body);
        assert!(lb_json.contains("Nights"));
        assert!(lb_json.contains("Frank Ocean"));

        let (status, _, _) = raw_get(addr, "/art/invalid-path").await;
        assert_eq!(status, 400);

        let missing = "0".repeat(64);
        let (status, _, _) = raw_get(addr, &format!("/art/{missing}")).await;
        assert_eq!(status, 404);

        let (status, headers, body) = raw_get(addr, &format!("/art/{hash}")).await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("image/png"));
        assert_eq!(body, png);

        let _ = shutdown.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn enforces_host_origin_fetch_site_headers_and_sse_cap() {
        let dir = unique_temp_dir("security");
        let art_cache = ArtCache::new(&dir);
        let store = SqliteStore::open_in_memory().unwrap();
        let (addr, shutdown) = spawn_test_server(store, art_cache, 0).await;

        let (status, _, _) =
            raw_get_with_headers(addr, "/api/health", &[], Some("evil.example:8742")).await;
        assert_eq!(status, 403);

        let (status, _, _) = raw_get_with_headers(
            addr,
            "/api/health",
            &[("Origin", "https://evil.example")],
            None,
        )
        .await;
        assert_eq!(status, 403);

        let (status, _, _) = raw_get_with_headers(
            addr,
            "/api/health",
            &[("Sec-Fetch-Site", "cross-site")],
            None,
        )
        .await;
        assert_eq!(status, 403);

        let (status, _, _) = raw_get_with_headers(
            addr,
            "/api/health",
            &[("Sec-Fetch-Site", "same-site")],
            None,
        )
        .await;
        assert_eq!(status, 403);

        let (status, _, _) =
            raw_get_with_headers(addr, "/api/health", &[], Some("127.0.0.1")).await;
        assert_eq!(status, 403);

        let (status, _, _) = raw_get_with_headers(
            addr,
            "/api/health",
            &[("Origin", "http://localhost")],
            None,
        )
        .await;
        assert_eq!(status, 403);

        let valid_origin = format!("http://127.0.0.1:{}", addr.port());
        let (status, headers, _) = raw_get_with_headers(
            addr,
            "/api/health",
            &[
                ("Origin", valid_origin.as_str()),
                ("Sec-Fetch-Site", "same-origin"),
            ],
            None,
        )
        .await;
        assert_eq!(status, 200);
        let lower = headers.to_ascii_lowercase();
        assert!(lower.contains("content-security-policy:"));
        assert!(lower.contains("x-content-type-options: nosniff"));
        assert!(lower.contains("x-frame-options: deny"));
        assert!(lower.contains("referrer-policy: no-referrer"));

        let (status, _, _) = raw_get(addr, "/api/events/stream").await;
        assert_eq!(status, 429);

        let _ = shutdown.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bind_listener_falls_back_when_port_is_occupied() {
        let occupied = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        let cfg = WebServerConfig {
            host: "127.0.0.1".to_string(),
            port: occupied_port,
        };

        let strict_err = bind_listener(&cfg, false).await.unwrap_err();
        assert_eq!(strict_err.kind(), std::io::ErrorKind::AddrInUse);

        let (fallback, addr) = bind_listener(&cfg, true).await.unwrap();
        assert_ne!(addr.port(), occupied_port);
        drop(fallback);
        drop(occupied);
    }
}
