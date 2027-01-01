# TUMAA

**Totally Useless Music Analytics App** — a local-first Windows background system tray daemon and `localhost` web dashboard that quietly keeps tabs on whatever you're listening to across Spotify, YouTube, browsers, and desktop media players.

Look, before you get your hopes up or start reading the source code with actual engineering standards, let's get something out of the way right now.

**This entire app is 100% vibe-coded. The author does not know Rust.**

Not "a little rusty." Not "transitioning from C++." Literally zero. The guy couldn't write a lifetime annotation if his life depended on it. He saw `Arc<Mutex<SqliteStore>>`, stared blankly at the screen, assumed it was some kind of spell incantation, and hit Tab anyway. He picked Rust—the famously unforgiving, compiler-yells-at-you-until-you-give-up systems language—purely because "blazingly fast and memory safe" sounded impressive on the internet, and then immediately outsourced 100% of the fighting with the borrow checker to an AI while leaning back in his chair and calling himself a "systems developer."

Is using a native compiled Rust binary with WinRT bindings and BLAKE3 hashing to count how many times you rage-skipped a song after four seconds complete overkill? Yes. Does the author have the energy to care? Not even a little. It compiles, the tests pass, and nobody had to bundle a 600 MB Electron app just to render a leaderboard. That's a win. Stop overthinking it.

---

## Why Does This Even Exist?

Because waiting until December for a mega-corporation to hand you a neon slideshow telling you that you were "in the top 0.5% of people who loop the same sad song at 3 AM" is ridiculous. And also because you listen to half your music on YouTube or random browser tabs that Spotify pretends don't exist.

TUMAA stays on your machine, talks straight to Windows' built-in media controls, and keeps your listening history in a plain local SQLite database that actually belongs to you. No accounts. No cloud sync. No OAuth circus. No API keys.

...Look, that almost sounded like a noble privacy manifesto, right? Don't get carried away—it's also because running a backend server costs money and requires actually knowing how to deploy things, and we both know that's not happening.

---

## What Actually Works Right Now (Phases 1–4 — Tray Daemon + Library Hygiene + Peak Analytics)

Current status on this branch: **the silent Windows system tray daemon, the live monochrome browser dashboard, reversible library-hygiene controls, and all five Phase 4 "totally useless" analytics views all work.** Double-click `tumaa.exe` in release mode and it quietly parks a little monochrome vinyl icon in your notification area with no terminal window haunting your taskbar.

### Playback Capture & Session Tracking
- **Zero-API-Key Windows SMTC Capture:** Hooks into Windows System Media Transport Controls (`GlobalSystemMediaTransportControlsSessionManager`) to watch Spotify, YouTube, YouTube Music, Chrome, Edge, Firefox, VLC, foobar2000, and pretty much anything else Windows sees playing audio.
- **Active Listening Clock (No Fake Hours):** Pauses actually stop the timer. Leaving a track paused for three hours while you wander off and forget your PC exists won't pad your listening stats.
- **Repeat-One Loop Detection:** Catches when a track jumps from near the end back to the start and logs each loop as its own play—so your 2 AM hyperfixation gets documented with brutal honesty.
- **Sleep / Hibernate Sanity Cap:** Caps single tick deltas at 60 seconds so closing your laptop lid overnight doesn't claim you listened to one 3-minute song for 8 straight hours.
- **Play / Skip / Partial Classification:**
  - **Played:** `>= 30s` of active listening, *or* `>= 50%` of the track's duration (so short interludes still count).
  - **Skipped:** Abandoned under `15s`.
  - **Partial:** Bailed between `15s` and `30s` before hitting 50%.
  - **Blip Guard:** Anything under `1s` is quietly tossed out so frantic tab-switching doesn't pollute your database.
- **Anti-Noise Defenses:**
  - Automatically ignores Spotify audio ads (`"Advertisement"` will not be your Artist of the Year).
  - Default **15-minute (`900s`) browser cap** so a 3-hour YouTube video essay about a dead MMO doesn't wreck your music charts.
  - Per-app `source_rules` in SQLite (`track`, `filter`, or `ignore` with custom min/max duration bounds).

### Cross-App Normalization & Local Storage
- **Smart Cross-App Deduplication:** Turns messy titles across different apps into one deterministic `canonical_key` so playing a song on Spotify and YouTube counts toward the *same* track:
  - Strips `- Topic` suffixes from YouTube Music auto-generated channels.
  - Splits `"Artist - Title"` when the uploader looks generic (`Official`, `VEVO`, `Records`, `YouTube`, etc.).
  - Scrubs trailing clutter like `(Official Video)`, `(Official Music Video)`, `[Lyrics]`, `(HD)`, `(4K)`, `(Remastered 2011)`, and friends—while keeping meaningful qualifiers like `(Live)` separate.
  - **Never overwrites raw history:** Original `raw_title`, `raw_artist`, and `raw_album` are preserved verbatim in `play_events`.
- **Bundled SQLite in WAL Mode:** Stored locally at `%APPDATA%\tumaa\tumaa.db` (zero external DLL setup; overrideable with `TUMAA_DATA_DIR`). Kept outside synced OneDrive folders on purpose because OneDrive touching a live SQLite WAL file is a horror movie.
- **Offline Album Art Cache:** Pulls thumbnails from SMTC (with timed WinRT reads and per-source timeout backoff), hashes them with **BLAKE3**, stores each unique cover once in `%APPDATA%\tumaa\art\`, rejects symlinks, and prunes oldest files above a `250 MiB` / `2,500`-file soft quota hourly (plus stale `.tmp.` leftovers).
- **CLI Commands Ready Today:** `tray` (default on Windows), `watch`, `serve`, `status`, `recent [N]`, and `help` (plus `-p` / `--port <PORT>` and `TUMAA_PORT`).

### System Tray Daemon & Library Hygiene (Phase 3)
- **Native Windows System Tray Icon:** Procedural monochrome vinyl icon with `Open Dashboard` (also on left-click), `Pause / Resume Tracking`, `Launch at Windows Login`, and `Quit TUMAA` (flushes the active session cleanly before exiting).
- **No Console Window in Release Builds:** Uses `windows_subsystem = "windows"` in release builds while calling `AttachConsole` for explicit CLI subcommands (`status`, `recent`, `watch`, `serve`, `help`).
- **Single-Instance Guard:** Uses a `data_dir`-scoped `Local\TUMAA-SingleInstance-<hash>` mutex and atomic `%APPDATA%\tumaa\runtime.port` so launching a second copy opens the existing dashboard tab and exits `0`.
- **Optional Launch at Windows Login:** Toggles `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TUMAA` with a quoted executable path.
- **Reversible Library Hygiene:** Hide tracks ("Not Music") with a 6-second Undo toast, restore hidden tracks, merge duplicates (flat 1-hop `merged_into_track_id`) and unmerge anytime, and edit per-app `source_rules` (`track` / `filter` / `ignore` + duration bounds) live from the **Manage** modal.
- **JSON & CSV Exports (`/api/export`):** Download a point-in-time snapshot as JSON or RFC 4180 CSV with automatic spreadsheet formula-injection neutralization.
- **Mutation Security:** All `POST`/`PUT`/`DELETE`/`PATCH` endpoints require `X-Tumaa-Request: 1`, JSON `Content-Type` when sending a body, single-value headers (duplicates rejected), `Cache-Control: no-store`, concurrency caps, and a `64 KiB` body limit on top of loopback `Host`/`Origin`/`Sec-Fetch-Site` checks.

### Phase 4 — Peak "Totally Useless" Analytics
- **Daily Listening Heatmap & 24-Hour Clock (`/api/stats/heatmap`):** GitHub-style 53-week monochrome contribution grid, current/longest streaks, and a 24-hour local-time (`localtime`) histogram with peak hour & chronotype badge (`Late-Night Owl`, `Early Bird`, `Daytime Listener`, `Evening Unwinder`).
- **Skip Hall of Shame vs. Zero-Skip Certified Bangers (`/api/stats/skips`):** Upgrades the dashboard into a dual-tab comparison showing overall skip rate, average time before smashing Next, and tracks you've played 3+ times with zero skips.
- **Hyperfixation / Loop Detector (`/api/stats/loops`):** Flags weekly baseline spikes (`>= 2×` your prior 28-day average) and new obsessions, plus back-to-back repeat streaks (consecutive plays within 5 minutes) with full merged-track coalescing.
- **Source Split Breakdown (`/api/stats/sources`):** Monochrome stacked percentage bar and clickable per-app ratios (`Plays` or `Time`) across Spotify, YouTube/browsers, and local players.
- **Offline "Mini Wrapped" Card Generator:** 100% client-side Canvas 2D renderer (`Ink` / `Paper` themes, `1080×1920` Story & `1080×1080` Square formats) using local `Geist Variable` and same-origin `/art/:hash` covers—download or copy PNG without relaxing CSP or touching the internet.

### Localhost HTTP API & Monochrome Dashboard (Phase 2)
- **Embedded Axum Server (`127.0.0.1:8742`):** Static assets are baked straight into the single `.exe` via `rust-embed`—reuse the browser you already have open instead of shipping another 600 MB Chromium instance. Automatically falls back to the next free loopback port if `8742` is busy or Windows gets moody, and supports `--port <PORT>` / `TUMAA_PORT`.
- **Live Now Playing + SSE Stream (`/api/events/stream`):** Instant track, pause, and play updates pushed straight to your browser (capped at 32 concurrent clients with automatic lag `resync`), paired with a smooth progress bar that doesn't snap backwards every two seconds.
- **On-Demand Leaderboards (`/api/leaderboard` & `/api/recent`):** Top Tracks, Top Artists, Top Sources, Skip Hall of Shame, and Recent Activity—generated straight from SQLite whenever you open the page. Slice by `Today`, `7D`, `30D`, `All`, or custom timestamps; filter by source app; toggle between **Plays** and **Listening Time**; automatically skips ignored tracks and coalesces flat 1-hop merged duplicates.
- **Local Album Art Endpoint (`/art/:hash`):** Serves cached covers straight from disk with strict 64-character lowercase hex BLAKE3 validation and immutable caching headers.
- **Round Minimalist Black-and-White UI:** Ollama-inspired monochrome design (light default + persisted dark-mode toggle), rounded cards and pill controls, dynamic source filter pills, zero external fonts/CDNs/trackers, and strict `textContent`/`createElement` rendering so a cursed YouTube video title can't inject HTML into your own dashboard.
- **Actually Hardened Loopback Security:** Rejects non-loopback `Host`, bad `Origin`, and cross-site `Sec-Fetch-Site` requests (anti-DNS-rebinding), attaches `CSP`, `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, and `CORP`, and stops leaking raw database errors on HTTP `500`. Yes, the author's vibe-coded music counter has stricter security headers than half the startups on Product Hunt. Don't make it weird.

---

## Planned Features (The "Yeah, Yeah, I'll Do It Tomorrow" Roadmap)

The author swears he's going to prompt his way through the rest of these. Probably after lunch. Or next Tuesday.

### Phase 2 — Localhost HTTP API & Real-Time Browser Dashboard
- [x] **Embedded Axum Server (`127.0.0.1:8742`):** Static assets baked right into the single `.exe` via `rust-embed`—reuse the browser you already have open instead of shipping another Chromium instance.
- [x] **Live Now Playing + SSE Stream (`/api/events/stream`):** Instant track/pause/play updates pushed to the dashboard with zero aggressive polling.
- [x] **On-Demand Leaderboards (`/api/leaderboard` & `/api/recent`):** Top Tracks, Top Artists, Top Sources, Skip Hall of Shame, and Recent Activity—generated instantly whenever you open the page.
- [x] **Flexible Slicing & Sorting:** Filter by `Today`, `7D`, `30D`, `All`, or custom date ranges; filter by source app; toggle rankings between **Plays** and **Listening Time**.
- [x] **Local Album Art Endpoint (`/art/:hash`):** Serves cached covers straight from disk with strict 64-character hex hash validation (no path traversal nonsense).
- [x] **Minimalist Offline UI & Security Hardening:** Round minimalist black-and-white interface with a light/dark theme toggle, zero external fonts/CDNs/trackers, anti-DNS-rebinding middleware, and strict security headers.

### Phase 3 — System Tray Daemon & Library Hygiene
- [x] **Native Windows System Tray Icon:** `Open Dashboard`, `Pause / Resume Tracking`, and `Quit` (flushes the active session cleanly before exiting).
- [x] **No Console Window in Release Builds:** Runs silently in the background without an ugly black terminal window haunting your taskbar.
- [x] **Single-Instance Guard:** Prevents launching two copies of the daemon to fight to the death over port `8742`.
- [x] **Optional "Launch at Windows Login" Toggle:** Set it once and forget it exists until you feel like judging your own taste.
- [x] **"Mark as Not Music / Ignore" Button:** Retroactively hides podcasts, memes, and accidental noise from leaderboards without deleting raw history.
- [x] **Manual Track Merge:** Reversibly combine duplicate tracks with weird cross-app metadata (`merged_into_track_id` coalescing).
- [x] **Source Rules Editor in the UI:** Configure `track` / `filter` / `ignore` and duration caps per app without touching raw SQL.
- [x] **Full Data Exports (`/api/export`):** Download your entire listening history as **JSON** or **CSV** whenever you want.

### Phase 4 — Peak "Totally Useless" Analytics
- [x] **Daily Listening Heatmap & 24-Hour Clock:** A GitHub-style contribution grid plus an hourly breakdown so you can stare directly at your 3 AM life choices.
- [x] **Skip Hall of Shame vs. Zero-Skip Certified Bangers:** Expose the tracks you claim to love versus the ones you smash Next on before the drums even kick in.
- [x] **Hyperfixation / Loop Detector:** Automatically flags whatever song suddenly spiked above your normal listening baseline this week—or got looped back-to-back.
- [x] **Source Split Breakdown:** See the exact ratio of your habits (e.g., `68% Spotify, 29% YouTube, 3% VLC`).
- [x] **Offline "Mini Wrapped" Card Generator:** Client-side `<canvas>` shareable summary cards generated 100% locally—no waiting for December.
- [ ] **Quantum Blockchain Skip Auditing & Automated Tax Filing:** Mints every sub-15-second skip onto a zero-knowledge L2 ledger, negotiates your internet bill over VoIP, and unlocks a secret boss fight if you replay the same chorus twelve times in a row. *(Note from whoever actually wrote this file: if this bullet point made it onto `main`, congratulations—you now have hard evidence that the author didn't even read this README update before hitting merge. Please open an issue and pretend you're genuinely hyped for the tax filing feature.)*

### Phase ∞ — Someday, Maybe (Don't Hold Your Breath)
- [ ] **Cross-Platform Capture Backends:** The `MediaWatcher` trait seam is already sitting there for Linux (`MPRIS`) and macOS, patiently waiting for someone who actually knows Rust to implement it.

---

## Project Layout

```text
src/
  main.rs          CLI entrypoint (tray, watch, serve, status, recent, help, --port)
  lib.rs           Library exports
  config.rs        Loopback bind (127.0.0.1:8742 / TUMAA_PORT), data paths, runtime.port, thresholds
  autostart.rs     HKCU\...\Run "Launch at Windows Login" toggle (Windows)
  model.rs         Core media snapshot, canonical track, play event, export snapshot, and source rule types
  normalize.rs     Cross-app title/artist cleanup and canonical key generation
  tracker.rs       Active-time session state machine, loop detector, ad & browser filters
  media/
    mod.rs         MediaWatcher trait and play/skip/partial classifier
    smtc.rs        Live Windows SMTC playback watcher, timed thumbnail reads, metadata caps
  storage/
    mod.rs         EventStore trait and typed StorageError
    schema.sql     SQLite schema (tracks, play_events, source_rules, schema_migrations)
    sqlite.rs      Bundled SQLite persistence, WAL mode, analytics, hygiene, and export queries
    art.rs         BLAKE3 content-addressed local album art cache with disk quota pruning
  analytics.rs     Time ranges, ranking modes, and leaderboard/recent row types
  web/mod.rs       Axum HTTP API, SSE stream, CSRF/loopback middleware, CSV/JSON export, embedded assets
  tray.rs          Windows STA system tray daemon, single-instance mutex, and console attach
web/               SolidJS 2.0 + Solid UI + Tailwind v4 dashboard source (built to web/dist/)
```

---

## Quick Start

You'll need Windows, a Rust toolchain (`rustup` / `cargo`), and [Bun](https://bun.sh) for building the frontend. Don't ask the author how to troubleshoot `rustup`—he just prays when the terminal turns red.

```powershell
# Check if the compiler is in a good mood today
# (build.rs automatically installs deps if missing and builds web/dist/ via Bun)
cargo check

# Run the unit tests (yes, there are actual tests—don't look so shocked)
cargo test

# Build the silent Windows release binary (auto-builds web/dist/ and bakes it into tumaa.exe)
cargo build --release

# Skip the automatic frontend build when web/dist/ is already up to date:
# $env:TUMAA_SKIP_WEB_BUILD = "1"

# Launch the system tray daemon directly (default command on Windows)
cargo run

# Watch Windows SMTC playback AND serve the live dashboard in foreground
cargo run -- watch

# Browse your existing history without starting SMTC capture
cargo run -- serve

# Optional: run Vite dev server with hot reload (proxies /api and /art to 127.0.0.1:8742)
cd web
bun run dev

# Pick a specific port if you're feeling picky (also configurable via TUMAA_PORT)
cargo run -- serve --port 9001

# Check config paths, logged event count, and whatever is currently playing
cargo run -- status

# Print the 20 most recent logged sessions
cargo run -- recent 20
```

Want verbose logs so you can watch SMTC snapshots roll in?

```powershell
$env:RUST_LOG = "tumaa=debug"
cargo run -- watch
```

Want to store the database somewhere else instead of `%APPDATA%\tumaa`? Set `TUMAA_DATA_DIR` before running.

---

## Privacy

- **Localhost only (and paranoid about it):** Binds strictly to `127.0.0.1` (never `0.0.0.0`), rejects non-loopback `Host` / bad `Origin` / cross-site `Sec-Fetch-Site` requests (anti-DNS-rebinding), and locks down the dashboard with a strict `CSP` and `nosniff` headers.
- **Your disk, your files:** SQLite database and cached album art live in `%APPDATA%\tumaa` (not your repo folder, and not anybody's cloud).
- **Zero telemetry, zero accounts, zero API keys:** Nobody else needs to know how many times you listened to that one anime opening on repeat.

---

## Contributing & Disclaimer

Found a bug? Want to add a feature? Feel free to open an issue or a pull request. Just know that if you submit clean, idiomatic Rust with fancy trait bounds, the author is going to stare at your diff blankly, nod slowly, and ask an AI to explain what you just did before hitting merge.

Provided as-is, with zero warranty, dubious craftsmanship, and just enough stubbornness to keep running.
