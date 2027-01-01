PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tracks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    canonical_key TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT,
    art_hash TEXT,
    is_ignored INTEGER NOT NULL DEFAULT 0 CHECK (is_ignored IN (0, 1)),
    merged_into_track_id INTEGER REFERENCES tracks(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS play_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE RESTRICT,
    source_app TEXT NOT NULL,
    raw_title TEXT NOT NULL,
    raw_artist TEXT NOT NULL,
    raw_album TEXT,
    started_at INTEGER NOT NULL,
    ended_at INTEGER NOT NULL,
    listened_ms INTEGER NOT NULL CHECK (listened_ms >= 0),
    track_duration_ms INTEGER CHECK (track_duration_ms IS NULL OR track_duration_ms >= 0),
    outcome TEXT NOT NULL CHECK (outcome IN ('played', 'skipped', 'partial'))
);

CREATE TABLE IF NOT EXISTS source_rules (
    source_app TEXT PRIMARY KEY,
    mode TEXT NOT NULL DEFAULT 'track' CHECK (mode IN ('track', 'filter', 'ignore')),
    max_duration_secs INTEGER CHECK (max_duration_secs IS NULL OR max_duration_secs > 0),
    min_duration_secs INTEGER CHECK (min_duration_secs IS NULL OR min_duration_secs >= 0),
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tracks_canonical_key ON tracks(canonical_key);
CREATE INDEX IF NOT EXISTS idx_play_events_started_at ON play_events(started_at);
CREATE INDEX IF NOT EXISTS idx_play_events_ended_at ON play_events(ended_at);
CREATE INDEX IF NOT EXISTS idx_play_events_track_started ON play_events(track_id, started_at);
CREATE INDEX IF NOT EXISTS idx_play_events_source_app ON play_events(source_app);
