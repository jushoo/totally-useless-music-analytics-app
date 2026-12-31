use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{Semaphore, broadcast, watch};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use tumaa::config::AppConfig;
use tumaa::media::MediaWatcher;
use tumaa::media::smtc::SmtcWatcher;
use tumaa::model::PlaybackStatus;
use tumaa::storage::EventStore;
use tumaa::storage::art::ArtCache;
use tumaa::storage::sqlite::SqliteStore;
use tumaa::tracker::{SessionTracker, snapshot_allowed_by_rule};
use tumaa::web::{AppState, LiveEvent, NowPlayingState, WebServerConfig};

#[tokio::main]
async fn main() {
    init_tracing();

    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = AppConfig::default();
    let mut positional = Vec::new();
    let mut idx = 0;

    while idx < raw_args.len() {
        match raw_args[idx].as_str() {
            "--port" | "-p" => {
                let Some(val) = raw_args.get(idx + 1) else {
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

    let command = positional.first().map(String::as_str).unwrap_or("watch");

    let result = match command {
        "watch" => run_watch(config).await,
        "serve" => run_serve(config).await,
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
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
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
        bound_port: Some(bound_addr.port()),
        sse_permits: Arc::new(Semaphore::new(tumaa::web::MAX_SSE_CLIENTS)),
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

async fn run_watch(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let db_path = config.db_path();
    let art_dir = config.art_dir();
    let store = Arc::new(Mutex::new(SqliteStore::open(&db_path)?));
    let art_cache = ArtCache::new(&art_dir);
    let mut tracker = SessionTracker::new(config.clone());

    let tracking_paused = Arc::new(AtomicBool::new(false));
    let (np_tx, np_rx) = watch::channel(None);
    let (events_tx, _ev_rx) = broadcast::channel(64);
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let web_cfg = WebServerConfig::from(&config);
    let (listener, bound_addr) = tumaa::web::bind_listener(&web_cfg, !config.port_explicit).await?;
    let web_state = Arc::new(AppState {
        store: store.clone(),
        art_cache: art_cache.clone(),
        started_at: Instant::now(),
        tracking_paused: tracking_paused.clone(),
        now_playing_rx: np_rx,
        events_tx: events_tx.clone(),
        bound_port: Some(bound_addr.port()),
        sse_permits: Arc::new(Semaphore::new(tumaa::web::MAX_SSE_CLIENTS)),
    });
    if bound_addr.port() != config.port {
        warn!(
            requested_port = config.port,
            bound_port = bound_addr.port(),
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

    let stop = Arc::new(AtomicBool::new(false));
    let mut rx = SmtcWatcher::spawn_stream(art_cache, stop.clone());

    info!(
        version = env!("CARGO_PKG_VERSION"),
        url = %format!("http://{bound_addr}"),
        db = %db_path.display(),
        art_dir = %art_dir.display(),
        "TUMAA watcher + dashboard started (press Ctrl+C to stop)"
    );

    let mut last_logged_key: Option<(String, String, String, PlaybackStatus)> = None;
    let mut last_published_key: Option<NowPlayingKey> = None;

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("Ctrl+C received, shutting down...");
                break;
            }
            maybe_snap = rx.recv() => {
                let Some(snap) = maybe_snap else {
                    warn!("SMTC watcher channel closed unexpectedly");
                    break;
                };

                let filtered_snap = match snap {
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
                            Ok(Ok(rule)) => {
                                if snapshot_allowed_by_rule(&s, rule.as_ref()) {
                                    Some(s)
                                } else {
                                    None
                                }
                            }
                            Ok(Err(err)) => {
                                warn!("failed to read source rule for {}: {err}", s.source_app);
                                Some(s)
                            }
                            Err(err) => {
                                warn!("source rule worker join failed: {err}");
                                Some(s)
                            }
                        }
                    }
                    None => None,
                };

                let log_key = filtered_snap.as_ref().map(|s| {
                    (s.source_app.clone(), s.artist.clone(), s.title.clone(), s.status)
                });
                if log_key != last_logged_key {
                    if let Some(ref s) = filtered_snap {
                        info!(
                            status = ?s.status,
                            source = %s.source_app,
                            artist = %s.artist,
                            title = %s.title,
                            "media update"
                        );
                    }
                    last_logged_key = log_key;
                }

                let now = Instant::now();
                let ts = unix_now();
                let pos_hint = filtered_snap.as_ref().and_then(|s| s.position_ms);

                if let Some(completed) = tracker.on_snapshot(filtered_snap, now, ts) {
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
                if current_key != last_published_key {
                    let _ = np_tx.send(current_np.clone());
                    let _ = events_tx.send(LiveEvent::NowPlaying {
                        state: current_np,
                    });
                    last_published_key = current_key;
                }
            }
        }
    }

    stop.store(true, Ordering::Release);
    if let Some(completed) = tracker.flush(Instant::now(), unix_now()) {
        persist_session(&store, &events_tx, completed).await;
    }
    let _ = np_tx.send(None);
    let _ = shutdown_tx.send(());
    let _ = web_task.await;
    info!("shutdown complete");
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NowPlayingKey {
    source_app: String,
    title: String,
    artist: String,
    album: Option<String>,
    status: PlaybackStatus,
    duration_ms: Option<u64>,
    position_ms: Option<u64>,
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
            position_ms: state.position_ms,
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
                source = %event.source_app,
                artist = %track.artist,
                title = %track.title,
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
            println!("  Now playing   : {:?} — {} — {} [{}]", s.status, s.artist, s.title, s.source_app);
            if let Some(dur) = s.duration_ms {
                let pos = s.position_ms.unwrap_or(0);
                println!("  Position      : {} / {}", format_duration(pos), format_duration(dur));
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
            Some(t) => format!("{} — {}", t.artist, t.title),
            None => format!("{} — {}", ev.raw_artist, ev.raw_title),
        };
        println!(
            "{:<8} {:<10} {:<18} {}",
            ev.outcome.as_str(),
            format_duration(ev.listened_ms),
            ev.source_app,
            label
        );
    }

    Ok(())
}

fn print_help() {
    println!("TUMAA v{} — Totally Useless Music Analytics App", env!("CARGO_PKG_VERSION"));
    println!();
    println!("Usage:");
    println!("  tumaa [watch]      Watch Windows SMTC playback and serve dashboard (default: 127.0.0.1:8742)");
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
