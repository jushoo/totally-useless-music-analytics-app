use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{delete, get, post};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use tracing::{error, info};

/// Maximum number of concurrent `/api/events/stream` SSE clients.
pub const MAX_SSE_CLIENTS: usize = 32;

/// Maximum number of concurrent `/api/export` snapshots/serializations.
pub const MAX_CONCURRENT_EXPORTS: usize = 2;

/// Maximum number of concurrent `/api/stats/*` analytics queries.
pub const MAX_CONCURRENT_STATS_QUERIES: usize = 4;

/// Maximum number of concurrent in-flight HTTP requests.
pub const MAX_CONCURRENT_REQUESTS: usize = 128;

/// Maximum permitted JSON request body size (64 KiB) for mutation endpoints.
pub const MAX_JSON_BODY_BYTES: usize = 64 * 1024;

/// Maximum allowed duration bound (24 hours) for per-source filter rules.
const MAX_RULE_DURATION_SECS: u64 = 86_400;

/// Maximum length (chars) for `source_app` rule identifiers.
const MAX_SOURCE_APP_CHARS: usize = 256;

/// Maximum search query length (chars) for `/api/tracks?q=`.
const MAX_TRACK_SEARCH_CHARS: usize = 256;

const CSP_HEADER: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

use crate::analytics::{
    HeatmapQuery, LeaderboardQuery, LoopStatsQuery, RankBy, SkipStatsQuery, SourceSplitQuery,
    TimeRange,
};
use crate::config::AppConfig;
use crate::model::{CanonicalTrack, ExportSnapshot, PlayOutcome, PlaybackStatus, SourceRule};
use crate::storage::StorageError;
use crate::storage::art::ArtCache;
use crate::storage::sqlite::SqliteStore;

#[derive(RustEmbed)]
#[folder = "web/dist/"]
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

/// Control command sent from HTTP handlers to the background tracking loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlCommand {
    SetPaused(bool),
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
    LibraryChanged,
    TrackingState {
        paused: bool,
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
    pub control_tx: Option<mpsc::Sender<ControlCommand>>,
    pub bound_port: Option<u16>,
    pub sse_permits: Arc<Semaphore>,
    pub export_permits: Arc<Semaphore>,
    pub request_permits: Arc<Semaphore>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    schema_version: u32,
    uptime_secs: u64,
    tracking_paused: bool,
    events_logged: u64,
    tracks_count: u64,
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

#[derive(Debug, Deserialize)]
struct TracksParams {
    q: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct IgnoreRequest {
    ignored: bool,
}

#[derive(Debug, Deserialize)]
struct MergeRequest {
    source_track_id: i64,
    target_track_id: i64,
}

#[derive(Debug, Deserialize)]
struct PauseRequest {
    paused: bool,
}

#[derive(Debug, Serialize)]
struct PauseResponse {
    tracking_paused: bool,
}

#[derive(Debug, Serialize)]
struct OkResponse {
    ok: bool,
}

#[derive(Debug, Deserialize)]
struct ExportParams {
    format: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HeatmapParams {
    days: Option<u32>,
    range: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
    source: Option<String>,
    tz_offset_mins: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct SkipStatsParams {
    range: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
    rank_by: Option<String>,
    source: Option<String>,
    limit: Option<usize>,
    min_banger_plays: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct LoopStatsParams {
    range: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
    source: Option<String>,
    limit: Option<usize>,
    min_recent_plays: Option<u64>,
    min_streak: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct SourceSplitParams {
    range: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
    rank_by: Option<String>,
    limit: Option<usize>,
}

/// Planned and active localhost HTTP routes.
pub fn describe_routes() -> &'static [(&'static str, &'static str, &'static str)] {
    &[
        ("GET", "/", "Serve embedded SolidJS dashboard assets"),
        ("GET", "/art/:hash", "Serve cached local album art bytes"),
        ("GET", "/api/health", "Daemon status, schema version, and counts"),
        ("GET", "/api/now-playing", "Current active SMTC session state"),
        ("GET", "/api/events/stream", "SSE live update stream"),
        ("GET", "/api/leaderboard", "On-demand ranked tracks, artists, and sources"),
        ("GET", "/api/recent", "Most recent non-ignored listening events"),
        ("GET", "/api/tracks", "List/search active canonical tracks"),
        ("POST", "/api/tracks/:id/ignore", "Toggle Not Music ignore flag"),
        ("GET", "/api/tracks/ignored", "List ignored canonical tracks"),
        ("POST", "/api/tracks/merge", "Non-destructively merge duplicate tracks"),
        ("POST", "/api/tracks/:id/unmerge", "Unmerge a previously merged track"),
        ("GET", "/api/tracks/merged", "List merged track relationships"),
        ("GET", "/api/rules", "List per-app source filtering rules"),
        ("PUT", "/api/rules", "Create or update a per-app source filtering rule"),
        ("DELETE", "/api/rules/:source_app", "Delete a per-app source filtering rule"),
        ("POST", "/api/control/pause", "Pause or resume playback tracking"),
        ("GET", "/api/export", "Export local history as JSON or CSV"),
        ("GET", "/api/stats/heatmap", "Daily activity grid and 24-hour clock"),
        ("GET", "/api/stats/skips", "Skip Hall of Shame and zero-skip certified bangers"),
        ("GET", "/api/stats/loops", "Hyperfixation spikes and repeat-loop detector"),
        ("GET", "/api/stats/sources", "Per-source listening share breakdown"),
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
        .route("/api/tracks", get(list_tracks_handler))
        .route("/api/tracks/ignored", get(list_ignored_tracks_handler))
        .route("/api/tracks/merged", get(list_merged_tracks_handler))
        .route("/api/tracks/merge", post(merge_tracks_handler))
        .route("/api/tracks/:id/ignore", post(ignore_track_handler))
        .route("/api/tracks/:id/unmerge", post(unmerge_track_handler))
        .route(
            "/api/rules",
            get(list_rules_handler)
                .put(upsert_rule_handler)
                .delete(delete_rule_query_handler),
        )
        .route("/api/rules/:source_app", delete(delete_rule_handler))
        .route("/api/control/pause", post(pause_handler))
        .route("/api/export", get(export_handler))
        .merge({
            let stats_permits = Arc::new(Semaphore::new(MAX_CONCURRENT_STATS_QUERIES));
            Router::new()
                .route("/api/stats/heatmap", get(stats_heatmap_handler))
                .route("/api/stats/skips", get(stats_skips_handler))
                .route("/api/stats/loops", get(stats_loops_handler))
                .route("/api/stats/sources", get(stats_sources_handler))
                .layer(middleware::from_fn_with_state(
                    stats_permits,
                    stats_concurrency_middleware,
                ))
        })
        .fallback(static_asset_handler)
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .with_state(state)
}

async fn stats_concurrency_middleware(
    State(stats_permits): State<Arc<Semaphore>>,
    req: Request,
    next: Next,
) -> Response {
    let Ok(_permit) = stats_permits.try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            "too many concurrent analytics queries",
        )
            .into_response();
    };
    next.run(req).await
}

async fn security_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let Ok(_req_permit) = state.request_permits.clone().try_acquire_owned() else {
        return with_security_headers(
            (StatusCode::SERVICE_UNAVAILABLE, "server busy").into_response(),
        );
    };

    let headers = req.headers();

    if headers.get_all(header::HOST).iter().count() != 1 {
        return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
    }
    let host_str = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let host_ok = host_str.is_some_and(|raw| is_allowed_loopback_host(raw, state.bound_port));
    if !host_ok {
        return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
    }

    let origin_count = headers.get_all(header::ORIGIN).iter().count();
    if origin_count > 1 {
        return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
    }
    if let Some(origin_val) = headers.get(header::ORIGIN) {
        let origin_ok = origin_val.to_str().ok().is_some_and(|raw| {
            is_allowed_origin(raw, state.bound_port)
                && host_str.is_some_and(|h| {
                    raw.trim()
                        .strip_prefix("http://")
                        .is_some_and(|origin_host| origin_host.eq_ignore_ascii_case(h.trim()))
                })
        });
        if !origin_ok {
            return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
        }
    }

    let fetch_site_count = headers.get_all("sec-fetch-site").iter().count();
    if fetch_site_count > 1 {
        return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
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

    let method = req.method();
    if matches!(
        *method,
        Method::POST | Method::PUT | Method::DELETE | Method::PATCH
    ) {
        if headers.get_all("x-tumaa-request").iter().count() != 1 {
            return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
        }
        let csrf_ok = headers
            .get("x-tumaa-request")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "1");
        if !csrf_ok {
            return with_security_headers((StatusCode::FORBIDDEN, "forbidden").into_response());
        }

        if matches!(*method, Method::POST | Method::PUT | Method::PATCH) {
            let ct_count = headers.get_all(header::CONTENT_TYPE).iter().count();
            if ct_count > 1 {
                return with_security_headers(
                    (StatusCode::UNSUPPORTED_MEDIA_TYPE, "expected application/json")
                        .into_response(),
                );
            }
            let content_type = headers.get(header::CONTENT_TYPE);
            let has_non_zero_length = headers
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .is_some_and(|len| len > 0);
            let has_transfer_encoding = headers.contains_key(header::TRANSFER_ENCODING);

            if content_type.is_some() || has_non_zero_length || has_transfer_encoding {
                let json_ok = content_type
                    .and_then(|v| v.to_str().ok())
                    .map(|raw| raw.split(';').next().unwrap_or("").trim())
                    .is_some_and(|media| media.eq_ignore_ascii_case("application/json"));
                if !json_ok {
                    return with_security_headers(
                        (StatusCode::UNSUPPORTED_MEDIA_TYPE, "expected application/json")
                            .into_response(),
                    );
                }
            }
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
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP_HEADER),
    );
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

fn parse_strict_port(raw: &str) -> Option<u16> {
    if raw.is_empty() || raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match raw.parse::<u16>() {
        Ok(p) if p > 0 => Some(p),
        _ => None,
    }
}

fn is_allowed_loopback_host(raw: &str, bound_port: Option<u16>) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('@')
        || trimmed.starts_with('[')
    {
        return false;
    }

    let (host, port) = if let Some((h, port_str)) = trimmed.rsplit_once(':') {
        let Some(p) = parse_strict_port(port_str) else {
            return false;
        };
        (h, Some(p))
    } else {
        (trimmed, None)
    };

    // Server binds strictly to IPv4 127.0.0.1; reject ::1 and arbitrary hosts.
    let host_ok = host.eq_ignore_ascii_case("127.0.0.1") || host.eq_ignore_ascii_case("localhost");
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

async fn static_asset_handler(method: Method, uri: Uri) -> Response {
    if !matches!(method, Method::GET | Method::HEAD) {
        return (StatusCode::METHOD_NOT_ALLOWED, "method not allowed").into_response();
    }
    let raw = uri.path().trim_start_matches('/');
    if raw.is_empty() {
        return serve_embedded("index.html");
    }
    if raw.contains("..") || raw.contains('\\') || raw.contains('\0') || raw.contains('%') {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let trimmed = raw.trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if lower == "api" || lower.starts_with("api/") || lower == "art" || lower.starts_with("art/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    if let Some(asset) = WebAssets::get(raw) {
        return serve_asset(raw, asset);
    }
    if lower == "assets" || lower.starts_with("assets/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let last_segment = trimmed.rsplit('/').next().unwrap_or(trimmed);
    if last_segment.contains('.') {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    serve_embedded("index.html")
}

fn serve_embedded(path: &str) -> Response {
    match WebAssets::get(path) {
        Some(asset) => serve_asset(path, asset),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

fn serve_asset(path: &str, asset: rust_embed::EmbeddedFile) -> Response {
    let mime = content_type_for_path(path);
    let cache_control = if path.starts_with("assets/") {
        "private, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let mut resp = Response::new(axum::body::Body::from(asset.data.into_owned()));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control));
    resp
}

async fn art_handler(
    AxumPath(hash): AxumPath<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !ArtCache::is_valid_hash(&hash) {
        return (StatusCode::BAD_REQUEST, "invalid art hash").into_response();
    }

    let cache = state.art_cache.clone();
    let res = tokio::task::spawn_blocking(move || cache.read_validated_bytes(&hash)).await;

    let (mime, bytes) = match res {
        Ok(Ok(Some(pair))) => pair,
        Ok(Ok(None)) => return (StatusCode::NOT_FOUND, "art not found").into_response(),
        Ok(Err(err)) => {
            error!("art read failed: {err}");
            return (StatusCode::NOT_FOUND, "art not found").into_response();
        }
        Err(err) => {
            error!("art read join failed: {err}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response();
        }
    };

    let mut resp = Response::new(axum::body::Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    resp
}

async fn health_handler(State(state): State<Arc<AppState>>) -> Response {
    let store = state.store.clone();
    let count_res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        let events = guard.count_events().map_err(|e| e.to_string())?;
        let tracks = guard.count_tracks().map_err(|e| e.to_string())?;
        Ok::<(u64, u64), String>((events, tracks))
    })
    .await;

    let (events_logged, tracks_count) = match count_res {
        Ok(Ok(pair)) => pair,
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
        tracks_count,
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

    // Subscribe BEFORE reading initial state so updates published between the two aren't missed.
    let rx = state.events_tx.subscribe();
    let initial_np = LiveEvent::NowPlaying {
        state: state.now_playing_rx.borrow().clone(),
    };
    let initial_pause = LiveEvent::TrackingState {
        paused: state.tracking_paused.load(Ordering::Acquire),
    };
    let initial = tokio_stream::iter([
        Ok::<Event, Infallible>(encode_sse_event(&initial_np)),
        Ok::<Event, Infallible>(encode_sse_event(&initial_pause)),
    ]);

    let updates = BroadcastStream::new(rx).filter_map(move |msg| {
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

async fn stats_heatmap_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<HeatmapParams>,
) -> Response {
    let query = HeatmapQuery {
        days: params.days.unwrap_or(365).clamp(7, 365),
        range: parse_time_range(params.range.as_deref(), params.start, params.end),
        source_app: parse_source_filter(params.source),
        tz_offset_mins: params.tz_offset_mins.map(|m| m.clamp(-840, 840)),
    };
    let now_unix = unix_now();
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard
            .query_heatmap_stats(&query, now_unix)
            .map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(stats)) => Json(stats).into_response(),
        Ok(Err(err)) => {
            error!("heatmap stats query failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("heatmap stats worker join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn stats_skips_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SkipStatsParams>,
) -> Response {
    let query = SkipStatsQuery {
        range: parse_time_range(params.range.as_deref(), params.start, params.end),
        rank_by: parse_rank_by(params.rank_by.as_deref()),
        source_app: parse_source_filter(params.source),
        limit: params.limit.unwrap_or(10).clamp(1, 50),
        min_banger_plays: params.min_banger_plays.unwrap_or(3).clamp(1, 50),
    };
    let now_unix = unix_now();
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard
            .query_skip_stats(&query, now_unix)
            .map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(stats)) => Json(stats).into_response(),
        Ok(Err(err)) => {
            error!("skip stats query failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("skip stats worker join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn stats_loops_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<LoopStatsParams>,
) -> Response {
    let query = LoopStatsQuery {
        range: parse_time_range(params.range.as_deref(), params.start, params.end),
        source_app: parse_source_filter(params.source),
        limit: params.limit.unwrap_or(8).clamp(1, 25),
        min_recent_plays: params.min_recent_plays.unwrap_or(4).clamp(2, 50),
        min_streak: params.min_streak.unwrap_or(3).clamp(2, 20),
    };
    let now_unix = unix_now();
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard
            .query_loop_stats(&query, now_unix)
            .map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(stats)) => Json(stats).into_response(),
        Ok(Err(err)) => {
            error!("loop stats query failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("loop stats worker join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn stats_sources_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SourceSplitParams>,
) -> Response {
    let query = SourceSplitQuery {
        range: parse_time_range(params.range.as_deref(), params.start, params.end),
        rank_by: parse_rank_by(params.rank_by.as_deref()),
        limit: params.limit.unwrap_or(20).clamp(1, 50),
    };
    let now_unix = unix_now();
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard
            .query_source_split(&query, now_unix)
            .map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(stats)) => Json(stats).into_response(),
        Ok(Err(err)) => {
            error!("source split query failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("source split worker join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn list_tracks_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<TracksParams>,
) -> Response {
    let limit = params.limit.unwrap_or(100).clamp(1, 500);
    let search: Option<String> = params
        .q
        .map(|s| s.chars().take(MAX_TRACK_SEARCH_CHARS).collect());
    let store = state.store.clone();

    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard
            .list_active_tracks(search.as_deref(), limit)
            .map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(rows)) => Json(rows).into_response(),
        Ok(Err(err)) => {
            error!("list tracks failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("list tracks join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn ignore_track_handler(
    AxumPath(track_id): AxumPath<i64>,
    State(state): State<Arc<AppState>>,
    Json(body): Json<IgnoreRequest>,
) -> Response {
    let store = state.store.clone();
    let ignored = body.ignored;

    let res = tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| StorageError::Database("database lock poisoned".to_string()))?;
        guard.set_track_ignored(track_id, ignored)
    })
    .await;

    match res {
        Ok(Ok(Some(track))) => {
            info!(track_id, ignored, "updated track ignore flag");
            let _ = state.events_tx.send(LiveEvent::LibraryChanged);
            Json(track).into_response()
        }
        Ok(Ok(None)) => (StatusCode::NOT_FOUND, "track not found").into_response(),
        Ok(Err(err)) => {
            error!("ignore track failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("ignore track join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn list_ignored_tracks_handler(State(state): State<Arc<AppState>>) -> Response {
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard.list_ignored_tracks().map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(rows)) => Json(rows).into_response(),
        Ok(Err(err)) => {
            error!("list ignored tracks failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("list ignored tracks join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn merge_tracks_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<MergeRequest>,
) -> Response {
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| StorageError::Database("database lock poisoned".to_string()))?;
        guard.merge_tracks(body.source_track_id, body.target_track_id)
    })
    .await;

    match res {
        Ok(Ok(())) => {
            info!(
                source_track_id = body.source_track_id,
                target_track_id = body.target_track_id,
                "merged tracks"
            );
            let _ = state.events_tx.send(LiveEvent::LibraryChanged);
            Json(OkResponse { ok: true }).into_response()
        }
        Ok(Err(StorageError::InvalidInput(msg))) => (StatusCode::BAD_REQUEST, msg).into_response(),
        Ok(Err(StorageError::NotFound(msg))) => (StatusCode::NOT_FOUND, msg).into_response(),
        Ok(Err(err)) => {
            error!("merge tracks failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("merge tracks join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn unmerge_track_handler(
    AxumPath(track_id): AxumPath<i64>,
    State(state): State<Arc<AppState>>,
) -> Response {
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| StorageError::Database("database lock poisoned".to_string()))?;
        guard.unmerge_track(track_id)
    })
    .await;

    match res {
        Ok(Ok(true)) => {
            info!(track_id, "unmerged track");
            let _ = state.events_tx.send(LiveEvent::LibraryChanged);
            Json(OkResponse { ok: true }).into_response()
        }
        Ok(Ok(false)) => (StatusCode::NOT_FOUND, "track is not merged").into_response(),
        Ok(Err(err)) => {
            error!("unmerge track failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("unmerge track join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn list_merged_tracks_handler(State(state): State<Arc<AppState>>) -> Response {
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard.list_merged_tracks().map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(rows)) => Json(rows).into_response(),
        Ok(Err(err)) => {
            error!("list merged tracks failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("list merged tracks join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn list_rules_handler(State(state): State<Arc<AppState>>) -> Response {
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard.list_source_rules().map_err(|e| e.to_string())
    })
    .await;

    match res {
        Ok(Ok(rules)) => Json(rules).into_response(),
        Ok(Err(err)) => {
            error!("list rules failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("list rules join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

fn is_disallowed_control_or_bidi(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

fn validate_source_app(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("source_app must not be empty");
    }
    if trimmed.chars().count() > MAX_SOURCE_APP_CHARS {
        return Err("source_app exceeds maximum length");
    }
    if trimmed.chars().any(is_disallowed_control_or_bidi) {
        return Err("source_app must not contain control or bidi characters");
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Deserialize)]
struct DeleteRuleQuery {
    source_app: String,
}

async fn upsert_rule_handler(
    State(state): State<Arc<AppState>>,
    Json(mut rule): Json<SourceRule>,
) -> Response {
    let source_app = match validate_source_app(&rule.source_app) {
        Ok(s) => s,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };
    rule.source_app = source_app;

    if let Some(max_s) = rule.max_duration_secs
        && (max_s == 0 || max_s > MAX_RULE_DURATION_SECS)
    {
        return (
            StatusCode::BAD_REQUEST,
            "max_duration_secs must be between 1 and 86400",
        )
            .into_response();
    }
    if let Some(min_s) = rule.min_duration_secs
        && min_s > MAX_RULE_DURATION_SECS
    {
        return (
            StatusCode::BAD_REQUEST,
            "min_duration_secs must be between 0 and 86400",
        )
            .into_response();
    }
    if let (Some(min_s), Some(max_s)) = (rule.min_duration_secs, rule.max_duration_secs)
        && max_s < min_s
    {
        return (
            StatusCode::BAD_REQUEST,
            "max_duration_secs must be greater than or equal to min_duration_secs",
        )
            .into_response();
    }

    let store = state.store.clone();
    let to_save = rule.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| StorageError::Database("database lock poisoned".to_string()))?;
        guard.upsert_source_rule(&to_save)
    })
    .await;

    match res {
        Ok(Ok(())) => {
            info!(
                source_app = ?rule.source_app,
                mode = rule.mode.as_str(),
                min_duration_secs = ?rule.min_duration_secs,
                max_duration_secs = ?rule.max_duration_secs,
                "saved source rule"
            );
            let _ = state.events_tx.send(LiveEvent::LibraryChanged);
            Json(rule).into_response()
        }
        Ok(Err(err)) => {
            error!("upsert rule failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("upsert rule join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn delete_rule_query_handler(
    Query(query): Query<DeleteRuleQuery>,
    State(state): State<Arc<AppState>>,
) -> Response {
    delete_rule_inner(&query.source_app, state).await
}

async fn delete_rule_handler(
    AxumPath(raw_source_app): AxumPath<String>,
    State(state): State<Arc<AppState>>,
) -> Response {
    delete_rule_inner(&raw_source_app, state).await
}

async fn delete_rule_inner(raw_source_app: &str, state: Arc<AppState>) -> Response {
    let source_app = match validate_source_app(raw_source_app) {
        Ok(s) => s,
        Err(msg) => return (StatusCode::BAD_REQUEST, msg).into_response(),
    };

    let audit_app = source_app.clone();
    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| StorageError::Database("database lock poisoned".to_string()))?;
        guard.delete_source_rule(&source_app)
    })
    .await;

    match res {
        Ok(Ok(true)) => {
            info!(source_app = ?audit_app, "deleted source rule");
            let _ = state.events_tx.send(LiveEvent::LibraryChanged);
            Json(OkResponse { ok: true }).into_response()
        }
        Ok(Ok(false)) => (StatusCode::NOT_FOUND, "source rule not found").into_response(),
        Ok(Err(err)) => {
            error!("delete rule failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
        Err(err) => {
            error!("delete rule join failed: {err}");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response()
        }
    }
}

async fn pause_handler(
    State(state): State<Arc<AppState>>,
    Json(body): Json<PauseRequest>,
) -> Response {
    let Some(tx) = &state.control_tx else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "tracking control unavailable in serve mode",
        )
            .into_response();
    };
    match tx.try_send(ControlCommand::SetPaused(body.paused)) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            return (StatusCode::TOO_MANY_REQUESTS, "control queue busy").into_response();
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "tracking control channel closed",
            )
                .into_response();
        }
    }
    state
        .tracking_paused
        .store(body.paused, Ordering::Release);
    info!(paused = body.paused, "tracking pause state updated via HTTP");
    let _ = state
        .events_tx
        .send(LiveEvent::TrackingState { paused: body.paused });
    Json(PauseResponse {
        tracking_paused: body.paused,
    })
    .into_response()
}

async fn export_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ExportParams>,
) -> Response {
    let Ok(_permit) = state.export_permits.clone().try_acquire_owned() else {
        return (StatusCode::TOO_MANY_REQUESTS, "another export is already running")
            .into_response();
    };

    let format = params
        .format
        .as_deref()
        .unwrap_or("json")
        .trim()
        .to_ascii_lowercase();
    if format != "json" && format != "csv" {
        return (StatusCode::BAD_REQUEST, "unsupported export format").into_response();
    }

    let store = state.store.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mut guard = store
            .lock()
            .map_err(|_| "database lock poisoned".to_string())?;
        guard.export_snapshot().map_err(|e| e.to_string())
    })
    .await;

    let snapshot = match res {
        Ok(Ok(snap)) => snap,
        Ok(Err(err)) => {
            error!("export snapshot failed: {err}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response();
        }
        Err(err) => {
            error!("export worker join failed: {err}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response();
        }
    };

    info!(
        format = %format,
        tracks = snapshot.tracks.len(),
        events = snapshot.play_events.len(),
        rules = snapshot.source_rules.len(),
        "exporting local listening history"
    );

    let date_stamp = format_utc_yyyymmdd(snapshot.exported_at_unix);
    let (body, content_type, ext) = if format == "csv" {
        (
            snapshot_to_csv(&snapshot).into_bytes(),
            "text/csv; charset=utf-8",
            "csv",
        )
    } else {
        let json = match serde_json::to_vec_pretty(&snapshot) {
            Ok(bytes) => bytes,
            Err(err) => {
                error!("export json serialization failed: {err}");
                return (StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
                    .into_response();
            }
        };
        (json, "application/json; charset=utf-8", "json")
    };

    let filename = format!("attachment; filename=\"tumaa-export-{date_stamp}.{ext}\"");
    let mut resp = Response::new(axum::body::Body::from(body));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(val) = HeaderValue::from_str(&filename) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
    }
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn snapshot_to_csv(snapshot: &ExportSnapshot) -> String {
    let tracks_by_id: HashMap<i64, &CanonicalTrack> =
        snapshot.tracks.iter().map(|t| (t.id, t)).collect();
    let mut out = String::with_capacity(256 + snapshot.play_events.len() * 160);
    out.push_str(
        "event_id,track_id,canonical_title,canonical_artist,canonical_album,is_ignored,merged_into_track_id,source_app,raw_title,raw_artist,raw_album,started_at_unix,ended_at_unix,listened_ms,track_duration_ms,outcome\r\n",
    );

    for ev in &snapshot.play_events {
        let track = tracks_by_id.get(&ev.track_id).copied();
        let canonical_title = track.map(|t| t.title.as_str()).unwrap_or("");
        let canonical_artist = track.map(|t| t.artist.as_str()).unwrap_or("");
        let canonical_album = track.and_then(|t| t.album.as_deref()).unwrap_or("");
        let is_ignored = track
            .map(|t| if t.is_ignored { "1" } else { "0" })
            .unwrap_or("0");
        let merged_into = track
            .and_then(|t| t.merged_into_track_id)
            .map(|id| id.to_string())
            .unwrap_or_default();
        let raw_album = ev.raw_album.as_deref().unwrap_or("");
        let duration = ev
            .track_duration_ms
            .map(|d| d.to_string())
            .unwrap_or_default();

        let event_id = ev.id.to_string();
        let track_id = ev.track_id.to_string();
        let started = ev.started_at_unix.to_string();
        let ended = ev.ended_at_unix.to_string();
        let listened = ev.listened_ms.to_string();

        write_csv_field(&mut out, &event_id, false);
        out.push(',');
        write_csv_field(&mut out, &track_id, false);
        out.push(',');
        write_csv_field(&mut out, canonical_title, true);
        out.push(',');
        write_csv_field(&mut out, canonical_artist, true);
        out.push(',');
        write_csv_field(&mut out, canonical_album, true);
        out.push(',');
        write_csv_field(&mut out, is_ignored, false);
        out.push(',');
        write_csv_field(&mut out, &merged_into, false);
        out.push(',');
        write_csv_field(&mut out, &ev.source_app, true);
        out.push(',');
        write_csv_field(&mut out, &ev.raw_title, true);
        out.push(',');
        write_csv_field(&mut out, &ev.raw_artist, true);
        out.push(',');
        write_csv_field(&mut out, raw_album, true);
        out.push(',');
        write_csv_field(&mut out, &started, false);
        out.push(',');
        write_csv_field(&mut out, &ended, false);
        out.push(',');
        write_csv_field(&mut out, &listened, false);
        out.push(',');
        write_csv_field(&mut out, &duration, false);
        out.push(',');
        write_csv_field(&mut out, ev.outcome.as_str(), true);
        out.push_str("\r\n");
    }

    out
}

/// Pure-Rust RFC 4180 CSV field encoder with spreadsheet formula-injection neutralization.
fn write_csv_field(out: &mut String, raw: &str, sanitize_formula: bool) {
    let trimmed_formula = raw
        .trim_start_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '\u{061C}'
                        | '\u{200B}'..='\u{200F}'
                        | '\u{2060}'
                        | '\u{FEFF}'
                )
        })
        .starts_with(['=', '+', '-', '@']);
    let needs_prefix = sanitize_formula
        && (raw.starts_with(['=', '+', '-', '@', '\t', '\r', '\n', '\x0b', '\x0c'])
            || trimmed_formula);
    let needs_quotes = raw.contains([',', '"', '\n', '\r']);

    if !needs_prefix && !needs_quotes {
        out.push_str(raw);
        return;
    }

    if needs_quotes {
        out.push('"');
        if needs_prefix {
            out.push('\'');
        }
        for ch in raw.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push('\'');
        out.push_str(raw);
    }
}

/// Convert Unix seconds to UTC `YYYYMMDD` using Howard Hinnant's `civil_from_days`.
fn format_utc_yyyymmdd(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}{m:02}{d:02}")
}

fn parse_time_range(range: Option<&str>, start: Option<i64>, end: Option<i64>) -> TimeRange {
    match range {
        Some("today") => TimeRange::Today,
        Some("7d") | Some("last_7_days") => TimeRange::Last7Days,
        Some("30d") | Some("last_30_days") => TimeRange::Last30Days,
        Some("all") | Some("all_time") => TimeRange::AllTime,
        Some("custom") => match (start, end) {
            (Some(start_unix), Some(end_unix)) if end_unix >= start_unix => TimeRange::Custom {
                start_unix,
                end_unix,
            },
            _ => TimeRange::Last7Days,
        },
        _ => TimeRange::Last7Days,
    }
}

fn parse_rank_by(raw: Option<&str>) -> RankBy {
    match raw {
        Some("duration") | Some("duration_ms") | Some("time") => RankBy::DurationMs,
        _ => RankBy::Plays,
    }
}

fn parse_source_filter(raw: Option<String>) -> Option<String> {
    raw.map(|s| {
        s.trim()
            .chars()
            .filter(|c| !is_disallowed_control_or_bidi(*c))
            .take(MAX_SOURCE_APP_CHARS)
            .collect::<String>()
    })
    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
}

fn parse_leaderboard_query(params: LeaderboardParams) -> LeaderboardQuery {
    LeaderboardQuery {
        range: parse_time_range(params.range.as_deref(), params.start, params.end),
        rank_by: parse_rank_by(params.rank_by.as_deref()),
        limit: params.limit.unwrap_or(10).clamp(1, 50),
        source_app: parse_source_filter(params.source),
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
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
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
        spawn_test_server_opts(store, art_cache, sse_limit, MAX_CONCURRENT_EXPORTS, true).await
    }

    async fn spawn_test_server_opts(
        store: SqliteStore,
        art_cache: ArtCache,
        sse_limit: usize,
        export_limit: usize,
        with_control: bool,
    ) -> (std::net::SocketAddr, tokio::sync::oneshot::Sender<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (_np_tx, np_rx) = watch::channel(None);
        let (ev_tx, _ev_rx) = broadcast::channel(16);
        let (control_tx, control_rx) = if with_control {
            let (tx, rx) = mpsc::channel(16);
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let state = Arc::new(AppState {
            store: Arc::new(Mutex::new(store)),
            art_cache,
            started_at: Instant::now(),
            tracking_paused: Arc::new(AtomicBool::new(false)),
            now_playing_rx: np_rx,
            events_tx: ev_tx,
            control_tx,
            bound_port: Some(addr.port()),
            sse_permits: Arc::new(Semaphore::new(sse_limit)),
            export_permits: Arc::new(Semaphore::new(export_limit)),
            request_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_REQUESTS)),
        });

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let router = build_router(state);

        tokio::spawn(async move {
            let _keep_control_rx = control_rx;
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        (addr, shutdown_tx)
    }

    async fn raw_request(
        addr: std::net::SocketAddr,
        method: &str,
        target: &str,
        extra_headers: &[(&str, &str)],
        body: Option<&[u8]>,
        host_override: Option<&str>,
    ) -> (u16, String, Vec<u8>) {
        let default_host = format!("127.0.0.1:{}", addr.port());
        let host = host_override.unwrap_or(&default_host);
        let mut req = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n");
        for (k, v) in extra_headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if let Some(b) = body {
            req.push_str(&format!("Content-Length: {}\r\n", b.len()));
        }
        req.push_str("Connection: close\r\n\r\n");
        let mut bytes = req.into_bytes();
        if let Some(b) = body {
            bytes.extend_from_slice(b);
        }

        let buf = tokio::task::spawn_blocking(move || {
            let mut stream = std::net::TcpStream::connect(addr).unwrap();
            stream.write_all(&bytes).unwrap();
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
        let resp_body = buf[split + 4..].to_vec();
        let status = headers
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        (status, headers, resp_body)
    }

    async fn raw_get_with_headers(
        addr: std::net::SocketAddr,
        target: &str,
        extra_headers: &[(&str, &str)],
        host_override: Option<&str>,
    ) -> (u16, String, Vec<u8>) {
        raw_request(addr, "GET", target, extra_headers, None, host_override).await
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
    async fn serves_spa_assets_and_fallback_routes_safely() {
        let dir = unique_temp_dir("spa");
        let art_cache = ArtCache::new(&dir);
        let store = SqliteStore::open_in_memory().unwrap();
        let (addr, shutdown) = spawn_test_server(store, art_cache, MAX_SSE_CLIENTS).await;

        let (status, headers, body) = raw_get(addr, "/").await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("text/html"));
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("TUMAA"));
        assert!(html.contains("<meta property=\"csp-nonce\""));

        let script_path = html
            .split("src=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .find(|p| p.starts_with("/assets/") && p.ends_with(".js"))
            .expect("bundled /assets/*.js script tag in index.html")
            .to_string();

        let (status, headers, _) = raw_get(addr, &script_path).await;
        assert_eq!(status, 200);
        let lower = headers.to_ascii_lowercase();
        assert!(lower.contains("text/javascript"));
        assert!(lower.contains("private, max-age=31536000, immutable"));

        let (status, headers, body) = raw_get(addr, "/rules").await;
        assert_eq!(status, 200);
        assert!(headers.to_ascii_lowercase().contains("text/html"));
        assert!(String::from_utf8_lossy(&body).contains("TUMAA"));

        for missing in [
            "/api",
            "/art",
            "/API/health",
            "/%61pi/health",
            "/assets/missing.js",
            "/assets/missing.js/",
            "/assets/nodot",
            "/api/missing",
        ] {
            let (status, _, _) = raw_get(addr, missing).await;
            assert_eq!(status, 404, "expected 404 for {missing}");
        }

        let (status, _, _) = raw_request(
            addr,
            "POST",
            "/rules",
            &[("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(status, 405);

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

    #[tokio::test]
    async fn enforces_csrf_content_type_body_limit_and_library_mutations() {
        let dir = unique_temp_dir("mutations");
        let art_cache = ArtCache::new(&dir);
        let mut store = SqliteStore::open_in_memory().unwrap();
        let (t1, _) = store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Song One".to_string(),
                raw_artist: "Artist A".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: 100,
                ended_at_unix: 160,
                listened_ms: 60_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();
        let (t2, _) = store
            .record_completed_session(&CompletedSession {
                source_app: "Chrome".to_string(),
                raw_title: "Song Two".to_string(),
                raw_artist: "Artist A".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: 200,
                ended_at_unix: 250,
                listened_ms: 50_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();

        let (addr, shutdown) = spawn_test_server(store, art_cache, MAX_SSE_CLIENTS).await;
        let json_hdrs = &[
            ("X-Tumaa-Request", "1"),
            ("Content-Type", "application/json; charset=utf-8"),
        ];

        // CSRF header required on POST/PUT/DELETE.
        let (s, _, _) = raw_request(
            addr,
            "POST",
            "/api/control/pause",
            &[("Content-Type", "application/json")],
            Some(br#"{"paused":true}"#),
            None,
        )
        .await;
        assert_eq!(s, 403);
        let (s, _, _) = raw_request(
            addr,
            "PUT",
            "/api/rules",
            &[("Content-Type", "application/json")],
            Some(br#"{"source_app":"Chrome","mode":"ignore"}"#),
            None,
        )
        .await;
        assert_eq!(s, 403);
        let (s, _, _) = raw_request(addr, "DELETE", "/api/rules/Chrome", &[], None, None).await;
        assert_eq!(s, 403);

        // Non-JSON Content-Type rejected on POST/PUT.
        let (s, _, _) = raw_request(
            addr,
            "POST",
            "/api/control/pause",
            &[("X-Tumaa-Request", "1"), ("Content-Type", "text/plain")],
            Some(b"paused=true"),
            None,
        )
        .await;
        assert_eq!(s, 415);

        // Oversized JSON body (> 64 KiB) rejected with 413.
        let huge = format!("{{\"source_app\":\"{}\",\"mode\":\"ignore\"}}", "a".repeat(70_000));
        let (s, _, _) = raw_request(addr, "PUT", "/api/rules", json_hdrs, Some(huge.as_bytes()), None).await;
        assert_eq!(s, 413);

        // Pause toggle updates /api/health.
        let (s, _, _) = raw_request(
            addr,
            "POST",
            "/api/control/pause",
            json_hdrs,
            Some(br#"{"paused":true}"#),
            None,
        )
        .await;
        assert_eq!(s, 200);
        let (s, _, body) = raw_get(addr, "/api/health").await;
        assert_eq!(s, 200);
        let health = String::from_utf8_lossy(&body);
        assert!(health.contains("\"tracking_paused\":true"));
        assert!(health.contains("\"tracks_count\":2"));

        // Ignore / restore + 404 on missing track.
        let (s, _, _) = raw_request(
            addr,
            "POST",
            "/api/tracks/9999/ignore",
            json_hdrs,
            Some(br#"{"ignored":true}"#),
            None,
        )
        .await;
        assert_eq!(s, 404);
        let (s, _, _) = raw_request(
            addr,
            "POST",
            &format!("/api/tracks/{}/ignore", t2.id),
            json_hdrs,
            Some(br#"{"ignored":true}"#),
            None,
        )
        .await;
        assert_eq!(s, 200);
        let (s, _, body) = raw_get(addr, "/api/tracks/ignored").await;
        assert_eq!(s, 200);
        assert!(String::from_utf8_lossy(&body).contains("Song Two"));
        let (s, _, _) = raw_request(
            addr,
            "POST",
            &format!("/api/tracks/{}/ignore", t2.id),
            json_hdrs,
            Some(br#"{"ignored":false}"#),
            None,
        )
        .await;
        assert_eq!(s, 200);

        // Merge validation, list merged, and bodyless unmerge.
        let self_merge = format!(
            "{{\"source_track_id\":{},\"target_track_id\":{}}}",
            t1.id, t1.id
        );
        let (s, _, _) =
            raw_request(addr, "POST", "/api/tracks/merge", json_hdrs, Some(self_merge.as_bytes()), None).await;
        assert_eq!(s, 400);

        let missing_merge = format!("{{\"source_track_id\":{},\"target_track_id\":9999}}", t1.id);
        let (s, _, _) =
            raw_request(addr, "POST", "/api/tracks/merge", json_hdrs, Some(missing_merge.as_bytes()), None).await;
        assert_eq!(s, 404);

        let valid_merge = format!(
            "{{\"source_track_id\":{},\"target_track_id\":{}}}",
            t2.id, t1.id
        );
        let (s, _, _) =
            raw_request(addr, "POST", "/api/tracks/merge", json_hdrs, Some(valid_merge.as_bytes()), None).await;
        assert_eq!(s, 200);

        let cycle_merge = format!(
            "{{\"source_track_id\":{},\"target_track_id\":{}}}",
            t1.id, t2.id
        );
        let (s, _, _) =
            raw_request(addr, "POST", "/api/tracks/merge", json_hdrs, Some(cycle_merge.as_bytes()), None).await;
        assert_eq!(s, 400);

        let (s, _, body) = raw_get(addr, "/api/tracks/merged").await;
        assert_eq!(s, 200);
        assert!(String::from_utf8_lossy(&body).contains("Song Two"));

        let (s, _, _) = raw_request(
            addr,
            "POST",
            &format!("/api/tracks/{}/unmerge", t2.id),
            &[("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(s, 200);
        let (s, _, _) = raw_request(
            addr,
            "POST",
            &format!("/api/tracks/{}/unmerge", t2.id),
            &[("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(s, 404);

        // Source rules CRUD and validation.
        let (s, _, _) = raw_request(
            addr,
            "PUT",
            "/api/rules",
            json_hdrs,
            Some(br#"{"source_app":"  ","mode":"ignore"}"#),
            None,
        )
        .await;
        assert_eq!(s, 400);
        let (s, _, _) = raw_request(
            addr,
            "PUT",
            "/api/rules",
            json_hdrs,
            Some(br#"{"source_app":"Chrome","mode":"filter","max_duration_secs":0}"#),
            None,
        )
        .await;
        assert_eq!(s, 400);
        let (s, _, _) = raw_request(
            addr,
            "PUT",
            "/api/rules",
            json_hdrs,
            Some(br#"{"source_app":"Chrome","mode":"filter","min_duration_secs":120,"max_duration_secs":60}"#),
            None,
        )
        .await;
        assert_eq!(s, 400);
        let (s, _, _) = raw_request(
            addr,
            "PUT",
            "/api/rules",
            json_hdrs,
            Some(br#"{"source_app":"Chrome","mode":"filter","min_duration_secs":30,"max_duration_secs":600}"#),
            None,
        )
        .await;
        assert_eq!(s, 200);
        let (s, _, body) = raw_get(addr, "/api/rules").await;
        assert_eq!(s, 200);
        assert!(String::from_utf8_lossy(&body).contains("\"Chrome\""));
        let (s, _, _) = raw_request(
            addr,
            "DELETE",
            "/api/rules/Chrome",
            &[("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(s, 200);
        let (s, _, _) = raw_request(
            addr,
            "DELETE",
            "/api/rules/Chrome",
            &[("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(s, 404);

        let _ = shutdown.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn exports_json_and_escapes_csv_formulas_and_rfc4180_chars() {
        let dir = unique_temp_dir("export");
        let art_cache = ArtCache::new(&dir);
        let mut store = SqliteStore::open_in_memory().unwrap();
        let payloads = [
            ("=CMD()|\"a,b\"\nline2", "+1Artist"),
            ("-1Track", "@SUM(A1)"),
            ("\tTabTitle", "\rCrArtist"),
            (" =LeadingSpace", "\n=LeadingNl"),
            ("\u{feff}=BomFormula", "NormalArtist"),
        ];
        for (idx, (title, artist)) in payloads.iter().enumerate() {
            store
                .record_completed_session(&CompletedSession {
                    source_app: "Chrome".to_string(),
                    raw_title: (*title).to_string(),
                    raw_artist: (*artist).to_string(),
                    raw_album: None,
                    art_hash: None,
                    started_at_unix: 100 + idx as i64 * 100,
                    ended_at_unix: 150 + idx as i64 * 100,
                    listened_ms: 50_000,
                    track_duration_ms: Some(180_000),
                    outcome: PlayOutcome::Played,
                })
                .unwrap();
        }

        let (addr, shutdown) = spawn_test_server(store, art_cache, MAX_SSE_CLIENTS).await;

        let (s, _, _) = raw_get(addr, "/api/export?format=xml").await;
        assert_eq!(s, 400);

        let (s, headers, body) = raw_get(addr, "/api/export?format=json").await;
        assert_eq!(s, 200);
        assert!(headers.to_ascii_lowercase().contains("attachment; filename=\"tumaa-export-"));
        let parsed: ExportSnapshot = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed.play_events.len(), 5);

        let (s, headers, body) = raw_get(addr, "/api/export?format=csv").await;
        assert_eq!(s, 200);
        assert!(headers.to_ascii_lowercase().contains("text/csv"));
        let csv = String::from_utf8(body).unwrap();
        assert!(csv.contains("\"'=CMD()|\"\"a,b\"\"\nline2\""));
        assert!(csv.contains("'+1Artist"));
        assert!(csv.contains("'-1Track"));
        assert!(csv.contains("'@SUM(A1)"));
        assert!(csv.contains("'\tTabTitle"));
        assert!(csv.contains("\"'\rCrArtist\""));
        assert!(csv.contains("' =LeadingSpace"));
        assert!(csv.contains("\"'\n=LeadingNl\""));
        assert!(csv.contains("'\u{feff}=BomFormula"));

        let _ = shutdown.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hardens_duplicate_headers_host_parsing_cache_control_pause_export_cap_and_rule_query() {
        let dir = unique_temp_dir("hardening");
        let art_cache = ArtCache::new(&dir);
        let png = b"\x89PNG\r\n\x1a\nhard-art";
        let hash = art_cache.store_bytes(png).unwrap().unwrap();
        let store = SqliteStore::open_in_memory().unwrap();
        let (addr, shutdown) = spawn_test_server_opts(store, art_cache, 2, 0, false).await;

        // Cache-Control headers on API vs /art/:hash.
        let (s, hdrs, _) = raw_get(addr, "/api/health").await;
        assert_eq!(s, 200);
        let lower = hdrs.to_ascii_lowercase();
        assert!(lower.contains("cache-control: no-store"));
        assert!(lower.contains("cross-origin-opener-policy: same-origin"));
        assert!(lower.contains("permissions-policy:"));
        assert!(lower.contains("form-action 'self'"));

        let (s, hdrs, _) = raw_get(addr, &format!("/art/{hash}")).await;
        assert_eq!(s, 200);
        assert!(hdrs.to_ascii_lowercase().contains("cache-control: private, max-age=31536000, immutable"));

        // Export semaphore cap returns 429 when saturated.
        let (s, _, _) = raw_get(addr, "/api/export?format=json").await;
        assert_eq!(s, 429);

        // Pause returns 503 when control_tx is unavailable (serve mode).
        let (s, _, _) = raw_request(
            addr,
            "POST",
            "/api/control/pause",
            &[("X-Tumaa-Request", "1"), ("Content-Type", "application/json")],
            Some(br#"{"paused":true}"#),
            None,
        )
        .await;
        assert_eq!(s, 503);

        // Strict host parsing rejects [::1] and +port syntax.
        let (s, _, _) =
            raw_get_with_headers(addr, "/api/health", &[], Some(&format!("[::1]:{}", addr.port()))).await;
        assert_eq!(s, 403);
        let (s, _, _) =
            raw_get_with_headers(addr, "/api/health", &[], Some(&format!("127.0.0.1:+{}", addr.port()))).await;
        assert_eq!(s, 403);

        // Duplicate Origin / X-Tumaa-Request rejected.
        let valid_origin = format!("http://127.0.0.1:{}", addr.port());
        let (s, _, _) = raw_get_with_headers(
            addr,
            "/api/health",
            &[("Origin", &valid_origin), ("Origin", &valid_origin)],
            None,
        )
        .await;
        assert_eq!(s, 403);
        let (s, _, _) = raw_request(
            addr,
            "DELETE",
            "/api/rules?source_app=foo%2Fbar",
            &[("X-Tumaa-Request", "1"), ("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(s, 403);

        // Query-based DELETE handles source_app values containing `/`.
        let (s, _, _) = raw_request(
            addr,
            "PUT",
            "/api/rules",
            &[("X-Tumaa-Request", "1"), ("Content-Type", "application/json")],
            Some(br#"{"source_app":"foo/bar","mode":"ignore"}"#),
            None,
        )
        .await;
        assert_eq!(s, 200);
        let (s, _, _) = raw_request(
            addr,
            "DELETE",
            "/api/rules?source_app=foo%2Fbar",
            &[("X-Tumaa-Request", "1")],
            None,
            None,
        )
        .await;
        assert_eq!(s, 200);

        let _ = shutdown.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_utc_date_correctly() {
        assert_eq!(format_utc_yyyymmdd(0), "19700101");
        assert_eq!(format_utc_yyyymmdd(1_709_164_800), "20240229");
        assert_eq!(format_utc_yyyymmdd(1_767_225_600), "20260101");
    }

    #[tokio::test]
    async fn serves_phase_4_stats_endpoints_with_clamping_and_security_headers() {
        let dir = unique_temp_dir("phase4");
        let art_cache = ArtCache::new(&dir);
        let mut store = SqliteStore::open_in_memory().unwrap();
        let now = unix_now();

        for i in 0..3 {
            store
                .record_completed_session(&CompletedSession {
                    source_app: "Spotify.exe".to_string(),
                    raw_title: "Loop Track".to_string(),
                    raw_artist: "Obsession Artist".to_string(),
                    raw_album: None,
                    art_hash: None,
                    started_at_unix: now - 1_200 + i * 240,
                    ended_at_unix: now - 1_020 + i * 240,
                    listened_ms: 180_000,
                    track_duration_ms: Some(180_000),
                    outcome: PlayOutcome::Played,
                })
                .unwrap();
        }
        store
            .record_completed_session(&CompletedSession {
                source_app: "Chrome".to_string(),
                raw_title: "Skipped Track".to_string(),
                raw_artist: "Nope".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: now - 100,
                ended_at_unix: now - 95,
                listened_ms: 5_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Skipped,
            })
            .unwrap();

        let (addr, shutdown) = spawn_test_server(store, art_cache, MAX_SSE_CLIENTS).await;

        let endpoints = [
            "/api/stats/heatmap?days=9999&tz_offset_mins=99999&range=all",
            "/api/stats/skips?range=all&limit=999&min_banger_plays=0",
            "/api/stats/loops?range=all&limit=999&min_streak=0&min_recent_plays=0",
            "/api/stats/sources?range=all&rank_by=duration&limit=999",
        ];

        for target in endpoints {
            // Valid loopback request succeeds with strict security headers and unchanged CSP.
            let (s, hdrs, body) = raw_get(addr, target).await;
            assert_eq!(s, 200, "expected 200 for {target}");
            let lower = hdrs.to_ascii_lowercase();
            assert!(lower.contains(&format!("content-security-policy: {}", CSP_HEADER.to_ascii_lowercase())));
            assert!(lower.contains("cache-control: no-store"));
            assert!(lower.contains("x-content-type-options: nosniff"));
            assert!(lower.contains("x-frame-options: deny"));

            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            if target.starts_with("/api/stats/heatmap") {
                assert_eq!(json["days_window"], 365);
                assert_eq!(json["hourly"].as_array().unwrap().len(), 24);
            } else if target.starts_with("/api/stats/skips") {
                assert_eq!(json["min_banger_plays"], 1);
                assert_eq!(json["certified_bangers"][0]["title"], "Loop Track");
                assert_eq!(json["hall_of_shame"][0]["title"], "Skipped Track");
            } else if target.starts_with("/api/stats/loops") {
                assert_eq!(json["loop_streaks"][0]["streak_count"], 3);
            } else if target.starts_with("/api/stats/sources") {
                assert_eq!(json["sources"].as_array().unwrap().len(), 2);
                assert_eq!(json["sources"][0]["source_app"], "Spotify.exe");
            }

            // Cross-site / bad Host / bad Origin blocked on every new stats route.
            let (s, _, _) =
                raw_get_with_headers(addr, target, &[], Some("evil.example:8742")).await;
            assert_eq!(s, 403, "expected 403 on bad Host for {target}");
            let (s, _, _) = raw_get_with_headers(
                addr,
                target,
                &[("Origin", "https://evil.example")],
                None,
            )
            .await;
            assert_eq!(s, 403, "expected 403 on bad Origin for {target}");
            let (s, _, _) = raw_get_with_headers(
                addr,
                target,
                &[("Sec-Fetch-Site", "cross-site")],
                None,
            )
            .await;
            assert_eq!(s, 403, "expected 403 on cross-site fetch for {target}");
        }

        // Verify lower-bound clamping, negative TZ offset clamping, and bogus range fallback.
        let (s, _, body) = raw_get(
            addr,
            "/api/stats/heatmap?days=1&tz_offset_mins=-99999&range=bogus",
        )
        .await;
        assert_eq!(s, 200);
        let hm: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(hm["days_window"], 7);
        assert_eq!(hm["hourly"].as_array().unwrap().len(), 24);

        let (s, _, body) = raw_get(addr, "/api/stats/sources?range=all&limit=0").await;
        assert_eq!(s, 200);
        let src: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(src["sources"].as_array().unwrap().len(), 1);

        // describe_routes() no longer marks implemented Phase 4 routes as planned.
        let routes = describe_routes();
        for path in [
            "/api/stats/heatmap",
            "/api/stats/skips",
            "/api/stats/loops",
            "/api/stats/sources",
        ] {
            let entry = routes
                .iter()
                .find(|(_, p, _)| *p == path)
                .unwrap_or_else(|| panic!("missing route description for {path}"));
            assert!(!entry.2.contains("planned"), "route {path} still marked planned");
        }

        let _ = shutdown.send(());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
