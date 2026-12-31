use tumaa::config::AppConfig;
use tumaa::media::MediaWatcher;
use tumaa::media::smtc::SmtcWatcher;
use tumaa::tray::TrayHandle;
use tumaa::web::{WebServerConfig, describe_routes, start_placeholder};

fn main() {
    let config = AppConfig::default();
    let watcher = SmtcWatcher::new();
    let _tray = TrayHandle::new();
    let web_cfg = WebServerConfig::from(&config);

    println!("TUMAA v{} (scaffold)", env!("CARGO_PKG_VERSION"));
    println!("  Dashboard URL : {}", config.dashboard_url());
    println!("  Database path : {}", config.db_path().display());
    println!("  Art cache dir : {}", config.art_dir().display());
    println!("  Media watcher : {}", watcher.name());
    println!("  Play rule     : >= {}s or >= {:.0}%", config.min_play_secs, config.min_play_ratio * 100.0);
    println!("  Skip rule     : < {}s", config.skip_threshold_secs);
    println!("  Web status    : {}", start_placeholder(&web_cfg));
    println!();
    println!("Planned localhost routes:");
    for (method, path, summary) in describe_routes() {
        println!("  {method:<4} {path:<24} {summary}");
    }
}
