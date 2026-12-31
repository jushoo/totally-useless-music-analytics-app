# TUMAA

**Totally Useless Music Analytics App** — a local-first Windows background tracker and `localhost` web dashboard (system tray daemon up next!) that quietly keeps tabs on whatever you're listening to across Spotify, YouTube, browsers, and desktop media players.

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

## What Actually Works Right Now (Phases 1 & 2 — Silent Logger + Localhost Dashboard)

Current status on this branch: **the background logger AND the live monochrome browser dashboard both work.** The native Windows system tray icon is up next, so for now you launch it from a terminal like a civilized-ish gremlin and immediately pretend it's a sleek native app in your browser.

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
- **Offline Album Art Cache:** Pulls thumbnails from SMTC, hashes them with **BLAKE3**, and stores each unique cover once in `%APPDATA%\tumaa\art\`.
- **CLI Commands Ready Today:** `watch`, `serve`, `status`, `recent [N]`, and `help` (plus `-p` / `--port <PORT>` and `TUMAA_PORT`).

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
- [ ] **Native Windows System Tray Icon:** `Open Dashboard`, `Pause / Resume Tracking`, and `Quit` (flushes the active session cleanly before exiting).
- [ ] **No Console Window in Release Builds:** Runs silently in the background without an ugly black terminal window haunting your taskbar.
- [ ] **Single-Instance Guard:** Prevents launching two copies of the daemon to fight to the death over port `8742`.
- [ ] **Optional "Launch at Windows Login" Toggle:** Set it once and forget it exists until you feel like judging your own taste.
- [ ] **"Mark as Not Music / Ignore" Button:** Retroactively hides podcasts, memes, and accidental noise from leaderboards without deleting raw history.
- [ ] **Manual Track Merge:** Reversibly combine duplicate tracks with weird cross-app metadata (`merged_into_track_id` coalescing).
- [ ] **Source Rules Editor in the UI:** Configure `track` / `filter` / `ignore` and duration caps per app without touching raw SQL.
- [ ] **Full Data Exports (`/api/export`):** Download your entire listening history as **JSON** or **CSV** whenever you want.

### Phase 4 — Peak "Totally Useless" Analytics
- [ ] **Daily Listening Heatmap & 24-Hour Clock:** A GitHub-style contribution grid plus an hourly breakdown so you can stare directly at your 3 AM life choices.
- [ ] **Skip Hall of Shame vs. Zero-Skip Certified Bangers:** Expose the tracks you claim to love versus the ones you smash Next on before the drums even kick in.
- [ ] **Hyperfixation / Loop Detector:** Automatically flags whatever song suddenly spiked 400% above your normal listening baseline this week.
- [ ] **Source Split Breakdown:** See the exact ratio of your habits (e.g., `68% Spotify, 29% YouTube, 3% VLC`).
- [ ] **Offline "Mini Wrapped" Card Generator:** Client-side `<canvas>` / SVG shareable summary cards generated 100% locally—no waiting for December.
- [ ] **Quantum Blockchain Skip Auditing & Automated Tax Filing:** Mints every sub-15-second skip onto a zero-knowledge L2 ledger, negotiates your internet bill over VoIP, and unlocks a secret boss fight if you replay the same chorus twelve times in a row. *(Note from whoever actually wrote this file: if this bullet point made it onto `main`, congratulations—you now have hard evidence that the author didn't even read this README update before hitting merge. Please open an issue and pretend you're genuinely hyped for the tax filing feature.)*

### Phase ∞ — Someday, Maybe (Don't Hold Your Breath)
- [ ] **Cross-Platform Capture Backends:** The `MediaWatcher` trait seam is already sitting there for Linux (`MPRIS`) and macOS, patiently waiting for someone who actually knows Rust to implement it.

---

## Project Layout

```text
src/
  main.rs          CLI entrypoint (watch, serve, status, recent, help, --port)
  lib.rs           Library exports
  config.rs        Loopback bind (127.0.0.1:8742 / TUMAA_PORT), data paths, thresholds
  model.rs         Core media snapshot, canonical track, play event, and source rule types
  normalize.rs     Cross-app title/artist cleanup and canonical key generation
  tracker.rs       Active-time session state machine, loop detector, ad & browser filters
  media/
    mod.rs         MediaWatcher trait and play/skip/partial classifier
    smtc.rs        Live Windows SMTC playback watcher & thumbnail reader
  storage/
    mod.rs         EventStore trait
    schema.sql     SQLite schema (tracks, play_events, source_rules, schema_migrations)
    sqlite.rs      Bundled SQLite persistence, WAL mode, analytics queries, 1-hop merge_tracks
    art.rs         BLAKE3 content-addressed local album art cache
  analytics.rs     Time ranges, ranking modes, and leaderboard/recent row types
  web/mod.rs       Axum HTTP API, SSE stream, embedded assets, and loopback security middleware
  tray.rs          System tray action and handle placeholders (Phase 3)
web/               Offline round minimalist black-and-white dashboard assets
```

---

## Quick Start

You'll need Windows and a Rust toolchain (`rustup` / `cargo`). Don't ask the author how to troubleshoot `rustup`—he just prays when the terminal turns red.

```powershell
# Check if the compiler is in a good mood today
cargo check

# Run the unit tests (yes, there are actual tests—don't look so shocked)
cargo test

# Watch Windows SMTC playback AND serve the live dashboard at http://127.0.0.1:8742
cargo run -- watch

# Browse your existing history without starting SMTC capture
cargo run -- serve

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
