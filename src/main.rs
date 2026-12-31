#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{Semaphore, broadcast, mpsc, oneshot, watch};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use tumaa::config::{AppConfig, read_runtime_port, remove_runtime_port, write_runtime_port};
use tumaa::media::MediaWatcher;
use tumaa::media::smtc::SmtcWatcher;
use tumaa::model::PlaybackStatus;
use tumaa::storage::EventStore;
use tumaa::storage::art::{ArtCache, DEFAULT_MAX_CACHE_BYTES, DEFAULT_MAX_CACHE_FILES};
use tumaa::storage::sqlite::SqliteStore;
use tumaa::tracker::SessionTracker;
use tumaa::tray::{
    SingleInstanceGuard, SingleInstanceResult, TrayAction, TrayUiProxy, TrayUiUpdate,
    attach_parent_console, format_tooltip, run_windows_tray_loop,
};
use tumaa::web::{
    AppState, ControlCommand, LiveEvent, MAX_CONCURRENT_EXPORTS, MAX_CONCURRENT_REQUESTS,
    NowPlayingState, WebServerConfig,
};

struct RuntimePortGuard(PathBuf);

impl Drop for RuntimePortGuard {
    fn drop(&mut self) {
        remove_runtime_port(&self.0);
    }
}

fn sanitize_cli_text(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn main() {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = AppConfig::default();
    let mut positional = Vec::new();
    let mut idx = 0;

    while idx < raw_args.len() {
        match raw_args[idx].as_str() {
            "--port" | "-p" => {
                let Some(val) = raw_args.get(idx + 1) else {
                    attach_parent_console();
                    eprintln!("Missing value for {}\n", raw_args[idx]);
                    print_help();
                    std::process::exit(2);
                };
                match val.trim().parse::<u16>() {
                    Ok(p) if p > 0 => {
                        config.port = p;
                        config.port_explicit = true;
                        idx += 2;
                    }
                    _ => {
                        attach_parent_console();
                        eprintln!("Invalid port: {val}\n");
                        print_help();
                        std::process::exit(2);
                    }
                }
            }
            arg if arg.starts_with("--port=") => {
                let val = &arg["--port=".len()..];
                match val.trim().parse::<u16>() {
                    Ok(p) if p > 0 => {
                        config.port = p;
                        config.port_explicit = true;
                        idx += 1;
                    }
                    _ => {
                        attach_parent_console();
                        eprintln!("Invalid port: {val}\n");
                        print_help();
                        std::process::exit(2);
                    }
                }
            }
            _ => {
                positional.push(raw_args[idx].clone());
                idx += 1;
            }
        }
    }

    let default_cmd = if cfg!(target_os = "windows") {
        "tray"
    } else {
        "watch"
    };
    let command = positional.first().map(String::as_str).unwrap_or(default_cmd);

    if command != "tray" {
        attach_parent_console();
    }

    init_tracing();

    let result = match command {
        "tray" => run_tray(config),
        "watch" => run_watch(config),
        "serve" => run_serve_blocking(config),
        "status" | "info" => run_status(config),
        "recent" => {
            let limit = positional
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(10)
                .clamp(1, 1000);
            run_recent(config, limit)
        }
        "help" | "-h" | "--help" => {
            print_help();
            Ok(())
        }
        other => {
            eprintln!("Unknown command: {other}\n");
            print_help();
            std::process::exit(2);
        }
    };

    if let Err(err) = result {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("tumaa=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

fn open_existing_dashboard(config: &AppConfig) {
    let port_path = config.runtime_port_path();
    let mut found = None;
    for _ in 0..10 {
        if let Some(port) = read_runtime_port(&port_path) {
            found = Some(port);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let Some(port) = found else {
        warn!(
            path = %port_path.display(),
            "TUMAA mutex is held, but runtime.port is missing or invalid; not opening a fallback port"
        );
        return;
    };
    let url = format!("http://127.0.0.1:{port}");
    info!(%url, "TUMAA is already running; opening existing dashboard");
    let _ = open::that(url);
}

fn run_tray(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let _instance = match SingleInstanceGuard::acquire(&config.data_dir)? {
        SingleInstanceResult::Acquired(guard) => guard,
        SingleInstanceResult::AlreadyRunning => {
            open_existing_dashboard(&config);
            return Ok(());
        }
    };

    let initial_autostart = tumaa::autostart::is_enabled().unwrap_or(false);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let (tray_exit_tx, tray_exit_rx) = oneshot::channel::<()>();
    let mut tray_exit_rx = Some(tray_exit_rx);
    let mut worker_handle: Option<std::thread::JoinHandle<()>> = None;

    let tray_result = run_windows_tray_loop(initial_autostart, |tray_rx, ui_proxy| {
        let quit_proxy_thread = ui_proxy.clone();
        let quit_proxy_err = ui_proxy.clone();
        let done_tx_thread = done_tx.clone();
        let exit_rx = tray_exit_rx.take();
        let cfg = config.clone();
        let spawned = std::thread::Builder::new()
            .name("tumaa-runtime".to_string())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let rt = tokio::runtime::Builder::new_multi_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| format!("failed to create Tokio runtime: {e}"))?;
                    rt.block_on(run_daemon_loop(
                        cfg,
                        Some(tray_rx),
                        Some(ui_proxy),
                        exit_rx,
                        false,
                    ))
                    .map_err(|e| e.to_string())
                }));
                let res = match outcome {
                    Ok(r) => r,
                    Err(_) => Err("background runtime thread panicked".to_string()),
                };
                if res.is_err() {
                    quit_proxy_thread.quit();
                }
                let _ = done_tx_thread.send(res);
            });
        match spawned {
            Ok(h) => worker_handle = Some(h),
            Err(err) => {
                let _ = done_tx.send(Err(format!("failed to spawn runtime thread: {err}")));
                quit_proxy_err.quit();
            }
        }
    });

    // Notify runtime if tray loop exited unexpectedly (e.g., GetMessageW error).
    let _ = tray_exit_tx.send(());
    drop(done_tx);

    if let Some(handle) = worker_handle {
        match done_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                let _ = handle.join();
            }
            Ok(Err(err)) => {
                let _ = handle.join();
                return Err(err.into());
            }
            Err(_) => {
                warn!("timed out waiting for background runtime flush");
            }
        }
    }

    tray_result?;
    Ok(())
}

fn run_watch(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let _instance = match SingleInstanceGuard::acquire(&config.data_dir)? {
        SingleInstanceResult::Acquired(guard) => guard,
        SingleInstanceResult::AlreadyRunning => {
            println!("TUMAA is already running. Opening existing dashboard...");
            open_existing_dashboard(&config);
            return Ok(());
        }
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(run_daemon_loop(config, None, None, None, true))
}

fn run_serve_blocking(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(run_serve(config))
}

async fn run_serve(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let db_path = config.db_path();
    let art_dir = config.art_dir();
    let store = Arc::new(Mutex::new(SqliteStore::open(&db_path)?));
    let art_cache = ArtCache::new(&art_dir);
    let tracking_paused = Arc::new(AtomicBool::new(false));
    let (_np_tx, np_rx) = watch::channel(None);
    let (events_tx, _ev_rx) = broadcast::channel(64);

    let web_cfg = WebServerConfig::from(&config);
    let (listener, bound_addr) = tumaa::web::bind_listener(&web_cfg, !config.port_explicit).await?;
    let state = Arc::new(AppState {
        store,
        art_cache,
        started_at: Instant::now(),
        tracking_paused,
        now_playing_rx: np_rx,
        events_tx,
        control_tx: None,
        bound_port: Some(bound_addr.port()),
        sse_permits: Arc::new(Semaphore::new(tumaa::web::MAX_SSE_CLIENTS)),
        export_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_EXPORTS)),
        request_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_REQUESTS)),
    });
    if bound_addr.port() != config.port {
        warn!(
            requested_port = config.port,
            bound_port = bound_addr.port(),
            "preferred port unavailable, fell back to free loopback port"
        );
    }

    info!(
        version = env!("CARGO_PKG_VERSION"),
        url = %format!("http://{bound_addr}"),
        db = %db_path.display(),
        "TUMAA dashboard server started (press Ctrl+C to stop)"
    );

    tumaa::web::serve_listener(listener, state, async {
        let _ = tokio::signal::ctrl_c().await;
        info!("Ctrl+C received, shutting down server...");
    })
    .await?;

    info!("shutdown complete");
    Ok(())
}

async fn run_daemon_loop(
    config: AppConfig,
    mut tray_rx: Option<mpsc::Receiver<TrayAction>>,
    tray_ui: Option<TrayUiProxy>,
    mut tray_exit_rx: Option<oneshot::Receiver<()>>,
    allow_ctrl_c: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let db_path = config.db_path();
    let art_dir = config.art_dir();
    let runtime_port_path = config.runtime_port_path();
    let store = Arc::new(Mutex::new(SqliteStore::open(&db_path)?));
    let art_cache = ArtCache::new(&art_dir);
    let mut tracker = SessionTracker::new(config.clone());

    let mut prune_interval = tokio::time::interval(Duration::from_secs(3600));
    prune_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let tracking_paused = Arc::new(AtomicBool::new(false));
    let (np_tx, np_rx) = watch::channel(None);
    let (events_tx, _ev_rx) = broadcast::channel(64);
    let (control_tx, mut control_rx) = mpsc::channel::<ControlCommand>(32);
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let web_cfg = WebServerConfig::from(&config);
    let (listener, bound_addr) = tumaa::web::bind_listener(&web_cfg, !config.port_explicit).await?;
    let bound_port = bound_addr.port();
    let _port_guard = if write_runtime_port(&runtime_port_path, bound_port).is_ok() {
        Some(RuntimePortGuard(runtime_port_path.clone()))
    } else {
        warn!(path = %runtime_port_path.display(), "failed to write runtime.port");
        None
    };

    let web_state = Arc::new(AppState {
        store: store.clone(),
        art_cache: art_cache.clone(),
        started_at: Instant::now(),
        tracking_paused: tracking_paused.clone(),
        now_playing_rx: np_rx,
        events_tx: events_tx.clone(),
        control_tx: Some(control_tx),
        bound_port: Some(bound_port),
        sse_permits: Arc::new(Semaphore::new(tumaa::web::MAX_SSE_CLIENTS)),
        export_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_EXPORTS)),
        request_permits: Arc::new(Semaphore::new(MAX_CONCURRENT_REQUESTS)),
    });
    if bound_port != config.port {
        warn!(
            requested_port = config.port,
            bound_port,
            "preferred port unavailable, fell back to free loopback port"
        );
    }
    let web_task = tokio::spawn(async move {
        if let Err(err) = tumaa::web::serve_listener(listener, web_state, async move {
            let _ = shutdown_rx.await;
        })
        .await
        {
            warn!("localhost web server exited with error: {err}");
        }
    });

    let mut smtc = SmtcWatcher::spawn_stream(art_cache.clone())?;

    info!(
        version = env!("CARGO_PKG_VERSION"),
        url = %format!("http://{bound_addr}"),
        db = %db_path.display(),
        art_dir = %art_dir.display(),
        "TUMAA daemon started"
    );

    let mut last_logged_key: Option<(String, String, String, PlaybackStatus)> = None;
    let mut last_published_key: Option<NowPlayingKey> = None;
    let mut last_published_pos: Option<(Instant, u64)> = None;
    let mut last_tooltip: Option<String> = None;

    let ctrl_c_future = async move {
        if allow_ctrl_c {
            let _ = tokio::signal::ctrl_c().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(ctrl_c_future);

    loop {
        tokio::select! {
            _ = &mut ctrl_c_future => {
                info!("Ctrl+C received, shutting down...");
                break;
            }
            _ = async {
                match tray_exit_rx.as_mut() {
                    Some(rx) => { let _ = rx.await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                info!("tray loop exited, shutting down...");
                break;
            }
            _ = prune_interval.tick() => {
                let prune_cache = art_cache.clone();
                tokio::task::spawn_blocking(move || {
                    match prune_cache.prune(DEFAULT_MAX_CACHE_BYTES, DEFAULT_MAX_CACHE_FILES) {
                        Ok(stats) if stats.removed_files > 0 => {
                            info!(
                                removed_files = stats.removed_files,
                                removed_bytes = stats.removed_bytes,
                                remaining_files = stats.remaining_files,
                                remaining_bytes = stats.remaining_bytes,
                                "pruned album art cache"
                            );
                        }
                        Ok(_) => {}
                        Err(err) => warn!("album art cache prune failed: {err}"),
                    }
                });
            }
            maybe_cmd = control_rx.recv() => {
                if let Some(ControlCommand::SetPaused(paused)) = maybe_cmd {
                    apply_pause_state(
                        paused,
                        &mut tracker,
                        &tracking_paused,
                        &store,
                        &np_tx,
                        &events_tx,
                        &tray_ui,
                        &mut last_published_key,
                        &mut last_published_pos,
                        &mut last_tooltip,
                    ).await;
                }
            }
            maybe_action = async {
                match tray_rx.as_mut() {
                    Some(ch) => ch.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(action) = maybe_action else {
                    info!("tray channel closed, shutting down...");
                    break;
                };
                match action {
                    TrayAction::OpenDashboard => {
                        let url = format!("http://127.0.0.1:{bound_port}");
                        tokio::task::spawn_blocking(move || {
                            if let Err(err) = open::that(&url) {
                                warn!("failed to open dashboard URL {url}: {err}");
                            }
                        });
                    }
                    TrayAction::TogglePause => {
                        let next_paused = !tracker.is_tracking_paused();
                        apply_pause_state(
                            next_paused,
                            &mut tracker,
                            &tracking_paused,
                            &store,
                            &np_tx,
                            &events_tx,
                            &tray_ui,
                            &mut last_published_key,
                            &mut last_published_pos,
                            &mut last_tooltip,
                        ).await;
                        let _ = events_tx.send(LiveEvent::TrackingState { paused: next_paused });
                    }
                    TrayAction::ToggleAutostart => {
                        let ui_cl = tray_ui.clone();
                        let res = tokio::task::spawn_blocking(|| {
                            let cur = tumaa::autostart::is_enabled()?;
                            let next = !cur;
                            tumaa::autostart::set_enabled(next)?;
                            Ok::<bool, tumaa::autostart::AutostartError>(next)
                        }).await;
                        match res {
                            Ok(Ok(enabled)) => {
                                info!(enabled, "updated Launch at Windows Login");
                                if let Some(ui) = ui_cl {
                                    ui.send(TrayUiUpdate::SetAutostart(enabled));
                                }
                            }
                            Ok(Err(err)) => {
                                warn!("failed to toggle autostart: {err}");
                                if let Some(ui) = ui_cl {
                                    let actual = tokio::task::spawn_blocking(|| {
                                        tumaa::autostart::is_enabled().unwrap_or(false)
                                    }).await.unwrap_or(false);
                                    ui.send(TrayUiUpdate::SetAutostart(actual));
                                }
                            }
                            Err(err) => {
                                warn!("autostart worker join failed: {err}");
                            }
                        }
                    }
                    TrayAction::Quit => {
                        info!("Quit requested from system tray, shutting down...");
                        break;
                    }
                }
            }
            maybe_snap = smtc.rx.recv() => {
                let Some(snap) = maybe_snap else {
                    warn!("SMTC watcher channel closed unexpectedly");
                    break;
                };

                let (filtered_snap, matched_rule) = match snap {
                    Some(s) => {
                        let store_cl = store.clone();
                        let app_name = s.source_app.clone();
                        let rule_res = tokio::task::spawn_blocking(move || {
                            store_cl
                                .lock()
                                .map_err(|_| "database lock poisoned".to_string())
                                .and_then(|g| g.get_source_rule(&app_name).map_err(|e| e.to_string()))
                        })
                        .await;
                        match rule_res {
                            Ok(Ok(rule)) => (Some(s), rule),
                            Ok(Err(err)) => {
                                // Fail closed: never bypass user privacy/ignore rules on lookup error.
                                warn!(source = ?s.source_app, "source rule lookup failed (failing closed): {err}");
                                (None, None)
                            }
                            Err(err) => {
                                warn!("source rule worker join failed (failing closed): {err}");
                                (None, None)
                            }
                        }
                    }
                    None => (None, None),
                };

                let log_key = filtered_snap.as_ref().map(|s| {
                    (s.source_app.clone(), s.artist.clone(), s.title.clone(), s.status)
                });
                if log_key != last_logged_key {
                    if let Some(ref s) = filtered_snap {
                        info!(
                            status = ?s.status,
                            source = ?s.source_app,
                            artist = ?s.artist,
                            title = ?s.title,
                            "media update"
                        );
                    }
                    last_logged_key = log_key;
                }

                let now = Instant::now();
                let ts = unix_now();
                let pos_hint = filtered_snap.as_ref().and_then(|s| s.position_ms);

                if let Some(completed) =
                    tracker.on_snapshot_with_rule(filtered_snap, matched_rule.as_ref(), now, ts)
                {
                    persist_session(&store, &events_tx, completed).await;
                }

                let current_np = tracker.active_session().map(|active| NowPlayingState {
                    source_app: active.source_app.clone(),
                    title: active.raw_title.clone(),
                    artist: active.raw_artist.clone(),
                    album: active.raw_album.clone(),
                    status: active.status,
                    duration_ms: active.duration_ms,
                    position_ms: pos_hint.or(active.last_position_ms),
                    listened_ms: active.elapsed_ms(now),
                    art_hash: active.art_hash.clone(),
                    updated_at_unix: ts,
                });

                let current_key = current_np.as_ref().map(NowPlayingKey::from_state);
                let drifted = match (current_np.as_ref(), last_published_pos) {
                    (Some(np), Some((prev_at, prev_pos))) if np.status == PlaybackStatus::Playing => {
                        let expected = prev_pos.saturating_add(now.saturating_duration_since(prev_at).as_millis() as u64);
                        let actual = np.position_ms.unwrap_or(expected);
                        actual.abs_diff(expected) > 5_000
                    }
                    _ => false,
                };
                if current_key != last_published_key || drifted {
                    let _ = np_tx.send(current_np.clone());
                    let _ = events_tx.send(LiveEvent::NowPlaying {
                        state: current_np.clone(),
                    });
                    last_published_key = current_key;
                    last_published_pos = current_np
                        .as_ref()
                        .and_then(|np| np.position_ms.map(|p| (now, p)));
                }

                let tip = format_tooltip(
                    tracker.is_tracking_paused(),
                    current_np
                        .as_ref()
                        .map(|n| (n.artist.as_str(), n.title.as_str())),
                );
                if last_tooltip.as_deref() != Some(tip.as_str()) {
                    if let Some(ui) = &tray_ui {
                        ui.send(TrayUiUpdate::SetTooltip(tip.clone()));
                    }
                    last_tooltip = Some(tip);
                }
            }
        }
    }

    smtc.stop_and_join();
    if let Some(completed) = tracker.flush(Instant::now(), unix_now()) {
        persist_session(&store, &events_tx, completed).await;
    }
    drop(_port_guard);
    let _ = np_tx.send(None);
    let _ = shutdown_tx.send(());
    let _ = web_task.await;
    if let Some(ui) = &tray_ui {
        ui.quit();
    }
    info!("shutdown complete");
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn apply_pause_state(
    paused: bool,
    tracker: &mut SessionTracker,
    tracking_paused: &Arc<AtomicBool>,
    store: &Arc<Mutex<SqliteStore>>,
    np_tx: &watch::Sender<Option<NowPlayingState>>,
    events_tx: &broadcast::Sender<LiveEvent>,
    tray_ui: &Option<TrayUiProxy>,
    last_published_key: &mut Option<NowPlayingKey>,
    last_published_pos: &mut Option<(Instant, u64)>,
    last_tooltip: &mut Option<String>,
) {
    tracking_paused.store(paused, Ordering::Release);
    if let Some(completed) = tracker.set_tracking_paused(paused, Instant::now(), unix_now()) {
        persist_session(store, events_tx, completed).await;
    }
    if paused {
        let _ = np_tx.send(None);
        let _ = events_tx.send(LiveEvent::NowPlaying { state: None });
        *last_published_key = None;
        *last_published_pos = None;
    }
    let active_tip = if paused {
        None
    } else {
        tracker
            .active_session()
            .map(|a| (a.raw_artist.as_str(), a.raw_title.as_str()))
    };
    let tip = format_tooltip(paused, active_tip);
    if let Some(ui) = tray_ui {
        ui.send(TrayUiUpdate::SetPaused(paused));
        ui.send(TrayUiUpdate::SetTooltip(tip.clone()));
    }
    *last_tooltip = Some(tip);
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NowPlayingKey {
    source_app: String,
    title: String,
    artist: String,
    album: Option<String>,
    status: PlaybackStatus,
    duration_ms: Option<u64>,
    art_hash: Option<String>,
}

impl NowPlayingKey {
    fn from_state(state: &NowPlayingState) -> Self {
        Self {
            source_app: state.source_app.clone(),
            title: state.title.clone(),
            artist: state.artist.clone(),
            album: state.album.clone(),
            status: state.status,
            duration_ms: state.duration_ms,
            art_hash: state.art_hash.clone(),
        }
    }
}

async fn persist_session(
    store: &Arc<Mutex<SqliteStore>>,
    events_tx: &broadcast::Sender<LiveEvent>,
    completed: tumaa::tracker::CompletedSession,
) {
    let store_cl = store.clone();
    let result = tokio::task::spawn_blocking(move || {
        store_cl
            .lock()
            .map_err(|_| "database lock poisoned".to_string())
            .and_then(|mut guard| {
                guard
                    .record_completed_session(&completed)
                    .map_err(|e| e.to_string())
            })
    })
    .await;

    match result {
        Ok(Ok((track, event))) => {
            info!(
                event_id = event.id,
                track_id = track.id,
                outcome = event.outcome.as_str(),
                listened_secs = format_args!("{:.1}", event.listened_ms as f64 / 1000.0),
                source = ?event.source_app,
                artist = ?track.artist,
                title = ?track.title,
                "recorded session"
            );
            let _ = events_tx.send(LiveEvent::SessionRecorded {
                event_id: event.id,
                track_id: track.id,
                title: track.title,
                artist: track.artist,
                outcome: event.outcome,
                listened_ms: event.listened_ms,
            });
        }
        Ok(Err(err)) => {
            warn!("failed to persist completed session: {err}");
        }
        Err(err) => {
            warn!("session persist worker join failed: {err}");
        }
    }
}

fn run_status(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let db_path = config.db_path();
    let art_dir = config.art_dir();
    let store = SqliteStore::open(&db_path)?;
    let event_count = store.count_events()?;

    let watcher = SmtcWatcher::with_art_cache(ArtCache::new(&art_dir));
    let snapshot = watcher.snapshot();

    println!("TUMAA v{}", env!("CARGO_PKG_VERSION"));
    println!("  Dashboard URL : {}", config.dashboard_url());
    println!("  Database path : {}", db_path.display());
    println!("  Art cache dir : {}", art_dir.display());
    println!("  Media watcher : {}", watcher.name());
    println!("  Events logged : {event_count}");
    println!(
        "  Play rule     : >= {}s or >= {:.0}% (skip < {}s)",
        config.min_play_secs,
        config.min_play_ratio * 100.0,
        config.skip_threshold_secs
    );

    match snapshot {
        Ok(Some(s)) => {
            println!(
                "  Now playing   : {:?} — {} — {} [{}]",
                s.status,
                sanitize_cli_text(&s.artist),
                sanitize_cli_text(&s.title),
                sanitize_cli_text(&s.source_app)
            );
            if let Some(dur) = s.duration_ms {
                let pos = s.position_ms.unwrap_or(0);
                println!(
                    "  Position      : {} / {}",
                    format_duration(pos),
                    format_duration(dur)
                );
            }
            if let Some(hash) = s.art_hash {
                println!("  Art hash      : {hash}");
            }
        }
        Ok(None) => println!("  Now playing   : (none)"),
        Err(err) => println!("  SMTC error    : {err}"),
    }

    Ok(())
}

fn run_recent(config: AppConfig, limit: usize) -> Result<(), Box<dyn std::error::Error>> {
    let store = SqliteStore::open(&config.db_path())?;
    let events = store.list_recent_events(limit)?;

    if events.is_empty() {
        println!("No play events recorded yet.");
        return Ok(());
    }

    println!(
        "{:<8} {:<10} {:<18} {}",
        "OUTCOME", "LISTENED", "SOURCE", "TRACK"
    );
    for ev in events {
        let label = match store.get_track(ev.track_id)? {
            Some(t) => format!(
                "{} — {}",
                sanitize_cli_text(&t.artist),
                sanitize_cli_text(&t.title)
            ),
            None => format!(
                "{} — {}",
                sanitize_cli_text(&ev.raw_artist),
                sanitize_cli_text(&ev.raw_title)
            ),
        };
        println!(
            "{:<8} {:<10} {:<18} {}",
            ev.outcome.as_str(),
            format_duration(ev.listened_ms),
            sanitize_cli_text(&ev.source_app),
            label
        );
    }

    Ok(())
}

fn print_help() {
    println!(
        "TUMAA v{} — Totally Useless Music Analytics App",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    println!("Usage:");
    println!("  tumaa [tray]       Run silent Windows system tray daemon + dashboard (default on Windows)");
    println!("  tumaa watch        Watch Windows SMTC playback and serve dashboard in foreground");
    println!("  tumaa serve        Serve the localhost dashboard without starting SMTC capture");
    println!("  tumaa status       Show config paths, event count, and current media session");
    println!("  tumaa recent [N]   Print the N most recent recorded play events (default: 10)");
    println!("  tumaa help         Show this help message");
    println!();
    println!("Options:");
    println!("  -p, --port <PORT>  Bind dashboard to a specific port (also configurable via TUMAA_PORT)");
}

fn format_duration(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins}m{secs:02}s")
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
