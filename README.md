# TUMAA

**Totally Useless Music Analytics App** — a local-first Windows system tray daemon with an on-demand `localhost` web dashboard for tracking what you listen to across Spotify, YouTube, browsers, and desktop media players.

- **No backend, no cloud sync:** all listening events and cached album art stay on your machine.
- **No API keys:** detects playback via Windows System Media Transport Controls (SMTC).
- **On-demand analytics:** generate leaderboards, skip stats, and time-sliced listening history whenever you open the dashboard.

> **Status:** Early scaffold. Core domain models, metadata normalization, play-outcome classification, SQLite schema, and placeholder dashboard assets are in place. Live SMTC capture, SQLite persistence, Axum HTTP server, and the tray icon thread are planned next.

## Project Layout

```text
src/
  main.rs          CLI/daemon entrypoint scaffold
  lib.rs           Library exports
  config.rs        Localhost bind, data paths, and play/skip thresholds
  model.rs         Core media snapshot, canonical track, and play event types
  normalize.rs     Cross-app title/artist cleanup and canonical key generation
  media/           MediaWatcher trait, play/skip classifier, and SMTC stub
  storage/         SQLite schema (schema.sql) and EventStore trait
  analytics.rs     Time ranges, ranking modes, and leaderboard query/row types
  web/             Localhost API route definitions and server placeholder
  tray.rs          System tray action and handle placeholders
web/               Offline dark-theme localhost dashboard assets
```

## Quick Start

```powershell
cargo check
cargo test
cargo run
```

## Privacy

By default, TUMAA is designed to bind strictly to `127.0.0.1` and store its SQLite database and cached album art in `%APPDATA%\tumaa`.
