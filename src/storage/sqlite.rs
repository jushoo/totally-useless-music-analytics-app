use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{CanonicalTrack, PlayEvent, PlayOutcome, SourceRule, SourceRuleMode};
use crate::normalize::{NormalizedTrack, normalize_track};
use crate::storage::{EventStore, SCHEMA_SQL, StorageError};
use crate::tracker::CompletedSession;

/// SQLite-backed implementation of [`EventStore`] using WAL mode.
pub struct SqliteStore {
    conn: Connection,
}

impl SqliteStore {
    /// Open or create the SQLite database at `path` and run schema initialization.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| StorageError::Io(format!("create db dir failed: {e}")))?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        Self::init(conn, true)
    }

    /// Open an in-memory SQLite database (useful for unit tests).
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        Self::init(conn, false)
    }

    fn init(conn: Connection, enable_wal: bool) -> Result<Self, StorageError> {
        if enable_wal {
            conn.execute_batch("PRAGMA journal_mode = WAL;")
                .map_err(db_err)?;
        }
        conn.execute_batch(
            "PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(db_err)?;
        conn.execute_batch(SCHEMA_SQL).map_err(db_err)?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![unix_now()],
        )
        .map_err(db_err)?;
        Ok(Self { conn })
    }

    /// Normalize, upsert the canonical track, and append the completed play event.
    pub fn record_completed_session(
        &mut self,
        session: &CompletedSession,
    ) -> Result<(CanonicalTrack, PlayEvent), StorageError> {
        let normalized = normalize_track(&session.raw_title, &session.raw_artist);
        let track = self.upsert_track(
            &normalized,
            session.raw_album.as_deref(),
            session.art_hash.as_deref(),
        )?;

        let mut event = PlayEvent {
            id: 0,
            track_id: track.id,
            source_app: session.source_app.clone(),
            raw_title: session.raw_title.clone(),
            raw_artist: session.raw_artist.clone(),
            raw_album: session.raw_album.clone(),
            started_at_unix: session.started_at_unix,
            ended_at_unix: session.ended_at_unix,
            listened_ms: session.listened_ms,
            track_duration_ms: session.track_duration_ms,
            outcome: session.outcome,
        };
        event.id = self.record_event(&event)?;
        Ok((track, event))
    }

    /// Count total recorded events in `play_events`.
    pub fn count_events(&self) -> Result<u64, StorageError> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM play_events", [], |row| row.get(0))
            .map_err(db_err)?;
        Ok(count.max(0) as u64)
    }

    /// Look up a canonical track by its primary key.
    pub fn get_track(&self, id: i64) -> Result<Option<CanonicalTrack>, StorageError> {
        self.conn
            .query_row(
                "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                 FROM tracks
                 WHERE id = ?1",
                params![id],
                row_to_track,
            )
            .optional()
            .map_err(db_err)
    }

    /// Fetch the filtering rule for `source_app`, if configured.
    pub fn get_source_rule(&self, source_app: &str) -> Result<Option<SourceRule>, StorageError> {
        self.conn
            .query_row(
                "SELECT source_app, mode, max_duration_secs, min_duration_secs
                 FROM source_rules
                 WHERE source_app = ?1",
                params![source_app],
                |row| {
                    let mode_raw: String = row.get(1)?;
                    let mode = SourceRuleMode::parse(&mode_raw).unwrap_or(SourceRuleMode::Track);
                    let max_dur: Option<i64> = row.get(2)?;
                    let min_dur: Option<i64> = row.get(3)?;
                    Ok(SourceRule {
                        source_app: row.get(0)?,
                        mode,
                        max_duration_secs: max_dur.map(|v| v.max(0) as u64),
                        min_duration_secs: min_dur.map(|v| v.max(0) as u64),
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    /// Insert or update a per-application filtering rule.
    pub fn upsert_source_rule(&mut self, rule: &SourceRule) -> Result<(), StorageError> {
        self.conn
            .execute(
                "INSERT INTO source_rules (source_app, mode, max_duration_secs, min_duration_secs, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(source_app) DO UPDATE SET
                   mode = excluded.mode,
                   max_duration_secs = excluded.max_duration_secs,
                   min_duration_secs = excluded.min_duration_secs,
                   updated_at = excluded.updated_at",
                params![
                    rule.source_app,
                    rule.mode.as_str(),
                    rule.max_duration_secs.map(|v| v as i64),
                    rule.min_duration_secs.map(|v| v as i64),
                    unix_now(),
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }
}

impl EventStore for SqliteStore {
    fn upsert_track(
        &mut self,
        normalized: &NormalizedTrack,
        album: Option<&str>,
        art_hash: Option<&str>,
    ) -> Result<CanonicalTrack, StorageError> {
        self.conn
            .execute(
                "INSERT INTO tracks (canonical_key, title, artist, album, art_hash, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(canonical_key) DO UPDATE SET
                   album = COALESCE(tracks.album, excluded.album),
                   art_hash = COALESCE(tracks.art_hash, excluded.art_hash)",
                params![
                    normalized.canonical_key,
                    normalized.title,
                    normalized.artist,
                    album,
                    art_hash,
                    unix_now(),
                ],
            )
            .map_err(db_err)?;

        self.conn
            .query_row(
                "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                 FROM tracks
                 WHERE canonical_key = ?1",
                params![normalized.canonical_key],
                row_to_track,
            )
            .map_err(db_err)
    }

    fn record_event(&mut self, event: &PlayEvent) -> Result<i64, StorageError> {
        self.conn
            .execute(
                "INSERT INTO play_events (
                    track_id,
                    source_app,
                    raw_title,
                    raw_artist,
                    raw_album,
                    started_at,
                    ended_at,
                    listened_ms,
                    track_duration_ms,
                    outcome
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    event.track_id,
                    event.source_app,
                    event.raw_title,
                    event.raw_artist,
                    event.raw_album,
                    event.started_at_unix,
                    event.ended_at_unix,
                    event.listened_ms as i64,
                    event.track_duration_ms.map(|v| v as i64),
                    event.outcome.as_str(),
                ],
            )
            .map_err(db_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    fn list_recent_events(&self, limit: usize) -> Result<Vec<PlayEvent>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, track_id, source_app, raw_title, raw_artist, raw_album,
                        started_at, ended_at, listened_ms, track_duration_ms, outcome
                 FROM play_events
                 ORDER BY ended_at DESC, id DESC
                 LIMIT ?1",
            )
            .map_err(db_err)?;

        let rows = stmt
            .query_map(params![limit as i64], |row| {
                let outcome_raw: String = row.get(10)?;
                let outcome = PlayOutcome::parse(&outcome_raw).unwrap_or(PlayOutcome::Partial);
                let listened_ms: i64 = row.get(8)?;
                let track_dur: Option<i64> = row.get(9)?;
                Ok(PlayEvent {
                    id: row.get(0)?,
                    track_id: row.get(1)?,
                    source_app: row.get(2)?,
                    raw_title: row.get(3)?,
                    raw_artist: row.get(4)?,
                    raw_album: row.get(5)?,
                    started_at_unix: row.get(6)?,
                    ended_at_unix: row.get(7)?,
                    listened_ms: listened_ms.max(0) as u64,
                    track_duration_ms: track_dur.map(|v| v.max(0) as u64),
                    outcome,
                })
            })
            .map_err(db_err)?;

        let mut events = Vec::new();
        for row in rows {
            events.push(row.map_err(db_err)?);
        }
        Ok(events)
    }
}

fn row_to_track(row: &rusqlite::Row<'_>) -> rusqlite::Result<CanonicalTrack> {
    let is_ignored: i64 = row.get(6)?;
    Ok(CanonicalTrack {
        id: row.get(0)?,
        canonical_key: row.get(1)?,
        title: row.get(2)?,
        artist: row.get(3)?,
        album: row.get(4)?,
        art_hash: row.get(5)?,
        is_ignored: is_ignored != 0,
        merged_into_track_id: row.get(7)?,
    })
}

fn db_err(err: rusqlite::Error) -> StorageError {
    StorageError::Database(err.to_string())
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

    #[test]
    fn initializes_schema_and_records_migration() {
        let store = SqliteStore::open_in_memory().unwrap();
        let version: i64 = store
            .conn
            .query_row("SELECT version FROM schema_migrations LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 1);
        assert_eq!(store.count_events().unwrap(), 0);
    }

    #[test]
    fn deduplicates_spotify_and_youtube_tracks_while_preserving_raw_events() {
        let mut store = SqliteStore::open_in_memory().unwrap();

        let spotify = CompletedSession {
            source_app: "Spotify.exe".to_string(),
            raw_title: "Bohemian Rhapsody - Remastered 2011".to_string(),
            raw_artist: "Queen".to_string(),
            raw_album: None,
            art_hash: None,
            started_at_unix: 100,
            ended_at_unix: 220,
            listened_ms: 120_000,
            track_duration_ms: Some(354_000),
            outcome: PlayOutcome::Played,
        };
        let youtube = CompletedSession {
            source_app: "Chrome".to_string(),
            raw_title: "Queen - Bohemian Rhapsody (Official Video)".to_string(),
            raw_artist: "Queen Official".to_string(),
            raw_album: Some("A Night at the Opera".to_string()),
            art_hash: Some("a".repeat(64)),
            started_at_unix: 300,
            ended_at_unix: 310,
            listened_ms: 10_000,
            track_duration_ms: Some(354_000),
            outcome: PlayOutcome::Skipped,
        };

        let (t1, e1) = store.record_completed_session(&spotify).unwrap();
        let (t2, e2) = store.record_completed_session(&youtube).unwrap();

        assert_eq!(t1.id, t2.id);
        assert_eq!(t2.album.as_deref(), Some("A Night at the Opera"));
        assert_eq!(t2.art_hash.as_deref(), Some("a".repeat(64).as_str()));
        assert_ne!(e1.id, e2.id);
        assert_eq!(store.count_events().unwrap(), 2);

        let fetched = store.get_track(t1.id).unwrap().unwrap();
        assert_eq!(fetched.canonical_key, "queen::bohemian rhapsody");

        let recent = store.list_recent_events(10).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].raw_title, youtube.raw_title);
        assert_eq!(recent[0].outcome, PlayOutcome::Skipped);
        assert_eq!(recent[1].raw_title, spotify.raw_title);
        assert_eq!(recent[1].outcome, PlayOutcome::Played);
    }

    #[test]
    fn upserts_and_reads_source_rules() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        assert_eq!(store.get_source_rule("Chrome").unwrap(), None);

        let rule = SourceRule {
            source_app: "Chrome".to_string(),
            mode: SourceRuleMode::Filter,
            max_duration_secs: Some(600),
            min_duration_secs: Some(30),
        };
        store.upsert_source_rule(&rule).unwrap();
        assert_eq!(store.get_source_rule("Chrome").unwrap(), Some(rule));
    }
}
