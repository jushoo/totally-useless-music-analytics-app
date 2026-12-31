use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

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

#[tokio::main]
async fn main() {
    init_tracing();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("watch");
    let config = AppConfig::default();

    let result = match command {
        "watch" => run_watch(config).await,
        "status" | "info" => run_status(config),
        "recent" => {
            let limit = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(10);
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

async fn run_watch(config: AppConfig) -> Result<(), Box<dyn std::error::Error>> {
    let db_path = config.db_path();
    let art_dir = config.art_dir();
    let mut store = SqliteStore::open(&db_path)?;
    let art_cache = ArtCache::new(&art_dir);
    let mut tracker = SessionTracker::new(config.clone());

    let stop = Arc::new(AtomicBool::new(false));
    let mut rx = SmtcWatcher::spawn_stream(art_cache, stop.clone());

    info!(
        version = env!("CARGO_PKG_VERSION"),
        db = %db_path.display(),
        art_dir = %art_dir.display(),
        "TUMAA silent logger started (press Ctrl+C to stop)"
    );

    let mut last_logged_key: Option<(String, String, String, PlaybackStatus)> = None;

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
                    Some(s) => match store.get_source_rule(&s.source_app) {
                        Ok(rule) => {
                            if snapshot_allowed_by_rule(&s, rule.as_ref()) {
                                Some(s)
                            } else {
                                None
                            }
                        }
                        Err(err) => {
                            warn!("failed to read source rule for {}: {err}", s.source_app);
                            Some(s)
                        }
                    },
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

                if let Some(completed) = tracker.on_snapshot(filtered_snap, Instant::now(), unix_now()) {
                    persist_session(&mut store, &completed);
                }
            }
        }
    }

    stop.store(true, Ordering::Release);
    if let Some(completed) = tracker.flush(Instant::now(), unix_now()) {
        persist_session(&mut store, &completed);
    }
    info!("shutdown complete");
    Ok(())
}

fn persist_session(store: &mut SqliteStore, completed: &tumaa::tracker::CompletedSession) {
    match store.record_completed_session(completed) {
        Ok((track, event)) => {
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
        }
        Err(err) => {
            warn!("failed to persist completed session: {err}");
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
    println!("  Dashboard URL : {} (Phase 2)", config.dashboard_url());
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
    println!("  tumaa [watch]      Watch Windows SMTC playback and log sessions to SQLite");
    println!("  tumaa status       Show config paths, event count, and current media session");
    println!("  tumaa recent [N]   Print the N most recent recorded play events (default: 10)");
    println!("  tumaa help         Show this help message");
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
