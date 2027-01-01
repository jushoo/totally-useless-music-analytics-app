use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, params_from_iter};
use tracing::warn;

use crate::analytics::{
    AnalyticsSummary, BangerTrackRow, DailyActivityBucket, HeatmapQuery, HeatmapStats,
    HourlyBucket, HyperfixationKind, HyperfixationRow, LeaderboardQuery, LeaderboardRow,
    LoopStats, LoopStatsQuery, LoopStreakRow, RankBy, RecentPlayRow, SkipStats, SkipStatsQuery,
    SkipTrackRow, SourceShareRow, SourceSplitQuery, SourceSplitStats, assign_heatmap_intensities,
    basis_points, chronotype_for_hour, compute_streaks, parse_ymd_to_epoch_day,
};
use crate::model::{
    CanonicalTrack, ExportSnapshot, MergedTrackRow, PlayEvent, PlayOutcome, SourceRule,
    SourceRuleMode,
};
use crate::normalize::{NormalizedTrack, normalize_track};
use crate::storage::{EventStore, SCHEMA_SQL, StorageError};
use crate::tracker::CompletedSession;

const DEFAULT_RECENT_IN_SUMMARY: usize = 15;
const MAX_LOOP_SCAN_EVENTS: i64 = 25_000;
const LOOP_GAP_GRACE_SECS: i64 = 300;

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
            let mode: String = conn
                .query_row("PRAGMA journal_mode = WAL;", [], |row| row.get(0))
                .map_err(db_err)?;
            if !mode.eq_ignore_ascii_case("wal") {
                warn!(journal_mode = %mode, "SQLite WAL mode was not enabled");
            }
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

    /// Normalize, upsert the canonical track, and append the completed play event atomically.
    pub fn record_completed_session(
        &mut self,
        session: &CompletedSession,
    ) -> Result<(CanonicalTrack, PlayEvent), StorageError> {
        let normalized = normalize_track(&session.raw_title, &session.raw_artist);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_err)?;

        tx.execute(
            "INSERT INTO tracks (canonical_key, title, artist, album, art_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(canonical_key) DO UPDATE SET
               album = COALESCE(tracks.album, excluded.album),
               art_hash = COALESCE(tracks.art_hash, excluded.art_hash)",
            params![
                normalized.canonical_key,
                normalized.title,
                normalized.artist,
                session.raw_album.as_deref(),
                session.art_hash.as_deref(),
                unix_now(),
            ],
        )
        .map_err(db_err)?;

        let track = tx
            .query_row(
                "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                 FROM tracks
                 WHERE canonical_key = ?1",
                params![normalized.canonical_key],
                row_to_track,
            )
            .map_err(db_err)?;

        tx.execute(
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
                track.id,
                session.source_app,
                session.raw_title,
                session.raw_artist,
                session.raw_album,
                session.started_at_unix,
                session.ended_at_unix,
                i64::try_from(session.listened_ms).unwrap_or(i64::MAX),
                session
                    .track_duration_ms
                    .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
                session.outcome.as_str(),
            ],
        )
        .map_err(db_err)?;
        let event_id = tx.last_insert_rowid();
        tx.commit().map_err(db_err)?;

        let event = PlayEvent {
            id: event_id,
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

    /// Count active (non-ignored, unmerged) canonical tracks.
    pub fn count_tracks(&self) -> Result<u64, StorageError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM tracks WHERE merged_into_track_id IS NULL AND is_ignored = 0",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)?;
        Ok(count.max(0) as u64)
    }

    /// Toggle a track's `is_ignored` flag without mutating or deleting raw history.
    pub fn set_track_ignored(
        &mut self,
        track_id: i64,
        ignored: bool,
    ) -> Result<Option<CanonicalTrack>, StorageError> {
        let changed = self
            .conn
            .execute(
                "UPDATE tracks SET is_ignored = ?1 WHERE id = ?2",
                params![i64::from(ignored), track_id],
            )
            .map_err(db_err)?;
        if changed == 0 {
            return Ok(None);
        }
        self.get_track(track_id)
    }

    /// List tracks marked as ignored / "not music" (capped at 500 rows).
    pub fn list_ignored_tracks(&self) -> Result<Vec<CanonicalTrack>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                 FROM tracks
                 WHERE is_ignored = 1
                 ORDER BY LOWER(artist) ASC, LOWER(title) ASC
                 LIMIT 500",
            )
            .map_err(db_err)?;
        let rows = stmt.query_map([], row_to_track).map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// List manually merged track relationships joined with their resolved target track (capped at 500 rows).
    pub fn list_merged_tracks(&self) -> Result<Vec<MergedTrackRow>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT s.id, s.title, s.artist, t.id, t.title, t.artist
                 FROM tracks s
                 JOIN tracks t ON t.id = s.merged_into_track_id
                 ORDER BY LOWER(t.artist) ASC, LOWER(t.title) ASC, LOWER(s.title) ASC
                 LIMIT 500",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(MergedTrackRow {
                    source_id: row.get(0)?,
                    source_title: row.get(1)?,
                    source_artist: row.get(2)?,
                    target_id: row.get(3)?,
                    target_title: row.get(4)?,
                    target_artist: row.get(5)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Clear `merged_into_track_id` for a previously merged track.
    pub fn unmerge_track(&mut self, track_id: i64) -> Result<bool, StorageError> {
        let changed = self
            .conn
            .execute(
                "UPDATE tracks
                 SET merged_into_track_id = NULL
                 WHERE id = ?1 AND merged_into_track_id IS NOT NULL",
                params![track_id],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    /// List active (non-ignored, unmerged) canonical tracks, optionally filtered by title/artist substring.
    pub fn list_active_tracks(
        &self,
        search: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CanonicalTrack>, StorageError> {
        let limit = limit.clamp(1, 500) as i64;
        let query_trimmed = search.map(str::trim).filter(|s| !s.is_empty());

        let (sql, bound): (&str, Vec<Value>) = if let Some(q) = query_trimmed {
            let escaped = escape_like(&q.to_lowercase());
            let pattern = format!("%{escaped}%");
            (
                "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                 FROM tracks
                 WHERE is_ignored = 0
                   AND merged_into_track_id IS NULL
                   AND (LOWER(title) LIKE ?1 ESCAPE '\\' OR LOWER(artist) LIKE ?1 ESCAPE '\\')
                 ORDER BY LOWER(artist) ASC, LOWER(title) ASC
                 LIMIT ?2",
                vec![Value::Text(pattern), Value::Integer(limit)],
            )
        } else {
            (
                "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                 FROM tracks
                 WHERE is_ignored = 0
                   AND merged_into_track_id IS NULL
                 ORDER BY LOWER(artist) ASC, LOWER(title) ASC
                 LIMIT ?1",
                vec![Value::Integer(limit)],
            )
        };

        let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
        let rows = stmt
            .query_map(params_from_iter(bound), row_to_track)
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// List configured source filtering rules ordered by application ID (capped at 500 rows).
    pub fn list_source_rules(&self) -> Result<Vec<SourceRule>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT source_app, mode, max_duration_secs, min_duration_secs
                 FROM source_rules
                 ORDER BY LOWER(source_app) ASC
                 LIMIT 500",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], row_to_source_rule)
            .map_err(db_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Delete a source filtering rule by application ID (case-insensitive).
    pub fn delete_source_rule(&mut self, source_app: &str) -> Result<bool, StorageError> {
        let changed = self
            .conn
            .execute(
                "DELETE FROM source_rules WHERE LOWER(source_app) = LOWER(?1)",
                params![source_app],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    /// Capture a consistent point-in-time snapshot of all local tables inside a single transaction.
    pub fn export_snapshot(&mut self) -> Result<ExportSnapshot, StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_err)?;

        let schema_version: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(version), 1) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)?;

        let mut tracks = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT id, canonical_key, title, artist, album, art_hash, is_ignored, merged_into_track_id
                     FROM tracks
                     ORDER BY id ASC",
                )
                .map_err(db_err)?;
            let rows = stmt.query_map([], row_to_track).map_err(db_err)?;
            for row in rows {
                tracks.push(row.map_err(db_err)?);
            }
        }

        let mut play_events = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT id, track_id, source_app, raw_title, raw_artist, raw_album,
                            started_at, ended_at, listened_ms, track_duration_ms, outcome
                     FROM play_events
                     ORDER BY started_at ASC, id ASC",
                )
                .map_err(db_err)?;
            let rows = stmt.query_map([], row_to_play_event).map_err(db_err)?;
            for row in rows {
                play_events.push(row.map_err(db_err)?);
            }
        }

        let mut source_rules = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT source_app, mode, max_duration_secs, min_duration_secs
                     FROM source_rules
                     ORDER BY source_app ASC",
                )
                .map_err(db_err)?;
            let rows = stmt.query_map([], row_to_source_rule).map_err(db_err)?;
            for row in rows {
                source_rules.push(row.map_err(db_err)?);
            }
        }

        tx.commit().map_err(db_err)?;

        Ok(ExportSnapshot {
            exported_at_unix: unix_now(),
            schema_version: schema_version.max(1) as u32,
            tracks,
            play_events,
            source_rules,
        })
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

    /// Fetch the filtering rule for `source_app` (case-insensitive, preferring exact match).
    pub fn get_source_rule(&self, source_app: &str) -> Result<Option<SourceRule>, StorageError> {
        self.conn
            .query_row(
                "SELECT source_app, mode, max_duration_secs, min_duration_secs
                 FROM source_rules
                 WHERE LOWER(source_app) = LOWER(?1)
                 ORDER BY CASE WHEN source_app = ?1 THEN 0 ELSE 1 END
                 LIMIT 1",
                params![source_app],
                row_to_source_rule,
            )
            .optional()
            .map_err(db_err)
    }

    /// Insert or update a per-application filtering rule (coalescing case variants atomically).
    pub fn upsert_source_rule(&mut self, rule: &SourceRule) -> Result<(), StorageError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_err)?;
        tx.execute(
            "DELETE FROM source_rules WHERE LOWER(source_app) = LOWER(?1) AND source_app != ?1",
            params![rule.source_app],
        )
        .map_err(db_err)?;
        tx.execute(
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
                rule.max_duration_secs
                    .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
                rule.min_duration_secs
                    .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
                unix_now(),
            ],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Merge `source_track_id` into `target_track_id` while maintaining a flat 1-hop invariant.
    ///
    /// Rejects self-merges, missing track IDs, and cycles, and flattens any tracks previously
    /// pointing to `source_track_id` directly onto the resolved root of `target_track_id`.
    pub fn merge_tracks(
        &mut self,
        source_track_id: i64,
        target_track_id: i64,
    ) -> Result<(), StorageError> {
        if source_track_id == target_track_id {
            return Err(StorageError::InvalidInput(
                "cannot merge a track into itself".to_string(),
            ));
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_err)?;

        let source_exists: Option<i64> = tx
            .query_row(
                "SELECT id FROM tracks WHERE id = ?1",
                params![source_track_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        if source_exists.is_none() {
            return Err(StorageError::NotFound("source track not found".to_string()));
        }

        let target_root: Option<i64> = tx
            .query_row(
                "SELECT COALESCE(merged_into_track_id, id) FROM tracks WHERE id = ?1",
                params![target_track_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        let Some(root_id) = target_root else {
            return Err(StorageError::NotFound("target track not found".to_string()));
        };

        if root_id == source_track_id {
            return Err(StorageError::InvalidInput(
                "cannot merge a track into its own merged target".to_string(),
            ));
        }

        tx.execute(
            "UPDATE tracks
             SET merged_into_track_id = ?1
             WHERE id = ?2 OR merged_into_track_id = ?2",
            params![root_id, source_track_id],
        )
        .map_err(db_err)?;

        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Compute on-demand analytics for a given time range, sort metric, and optional source filter.
    pub fn query_analytics(
        &self,
        query: &LeaderboardQuery,
        now_unix: i64,
    ) -> Result<AnalyticsSummary, StorageError> {
        let limit = query.limit.clamp(1, 100) as i64;
        let bounds = query.range.bounds(now_unix);
        let source_filter = query
            .source_app
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (where_sql, base_params) = build_filter_clause(bounds, source_filter);
        let order_sql = match query.rank_by {
            RankBy::Plays => "play_count DESC, total_listened_ms DESC",
            RankBy::DurationMs => "total_listened_ms DESC, play_count DESC",
        };
        let having_sql = match query.rank_by {
            RankBy::Plays => "HAVING play_count > 0",
            RankBy::DurationMs => "HAVING total_listened_ms > 0",
        };

        let totals_sql = format!(
            "SELECT
                COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(pe.listened_ms), 0),
                COUNT(DISTINCT CASE WHEN pe.outcome = 'played' THEN t.id END)
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}"
        );
        let (total_plays, total_skips, total_listened_ms, unique_tracks) = self
            .conn
            .query_row(&totals_sql, params_from_iter(base_params.clone()), |row| {
                let p: i64 = row.get(0)?;
                let s: i64 = row.get(1)?;
                let ms: i64 = row.get(2)?;
                let u: i64 = row.get(3)?;
                Ok((
                    p.max(0) as u64,
                    s.max(0) as u64,
                    ms.max(0) as u64,
                    u.max(0) as u64,
                ))
            })
            .map_err(db_err)?;

        let mut available_sources = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT DISTINCT source_app FROM play_events ORDER BY source_app ASC LIMIT 200")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(db_err)?;
            for row in rows {
                available_sources.push(row.map_err(db_err)?);
            }
        }

        let top_tracks = {
            let sql = format!(
                "SELECT
                    t.id,
                    t.title,
                    t.artist,
                    SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END) AS play_count,
                    SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END) AS skip_count,
                    SUM(pe.listened_ms) AS total_listened_ms,
                    t.art_hash
                 FROM play_events pe
                 JOIN tracks t_raw ON t_raw.id = pe.track_id
                 JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                 WHERE {where_sql}
                 GROUP BY t.id
                 {having_sql}
                 ORDER BY {order_sql}
                 LIMIT ?"
            );
            let mut p = base_params.clone();
            p.push(Value::Integer(limit));
            self.query_leaderboard_rows(&sql, p, true)?
        };

        let top_artists = {
            let sql = format!(
                "SELECT
                    NULL,
                    t.artist,
                    NULL,
                    SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END) AS play_count,
                    SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END) AS skip_count,
                    SUM(pe.listened_ms) AS total_listened_ms,
                    MAX(t.art_hash)
                 FROM play_events pe
                 JOIN tracks t_raw ON t_raw.id = pe.track_id
                 JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                 WHERE {where_sql} AND TRIM(t.artist) != ''
                 GROUP BY LOWER(TRIM(t.artist))
                 {having_sql}
                 ORDER BY {order_sql}
                 LIMIT ?"
            );
            let mut p = base_params.clone();
            p.push(Value::Integer(limit));
            self.query_leaderboard_rows(&sql, p, false)?
        };

        let top_sources = {
            let sql = format!(
                "SELECT
                    NULL,
                    pe.source_app,
                    NULL,
                    SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END) AS play_count,
                    SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END) AS skip_count,
                    SUM(pe.listened_ms) AS total_listened_ms,
                    NULL
                 FROM play_events pe
                 JOIN tracks t_raw ON t_raw.id = pe.track_id
                 JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                 WHERE {where_sql}
                 GROUP BY pe.source_app
                 {having_sql}
                 ORDER BY {order_sql}
                 LIMIT ?"
            );
            let mut p = base_params.clone();
            p.push(Value::Integer(limit));
            self.query_leaderboard_rows(&sql, p, false)?
        };

        let skip_shame = {
            let sql = format!(
                "SELECT
                    t.id,
                    t.title,
                    t.artist,
                    SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END) AS play_count,
                    SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END) AS skip_count,
                    SUM(pe.listened_ms) AS total_listened_ms,
                    t.art_hash
                 FROM play_events pe
                 JOIN tracks t_raw ON t_raw.id = pe.track_id
                 JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                 WHERE {where_sql}
                 GROUP BY t.id
                 HAVING skip_count > 0
                 ORDER BY skip_count DESC, total_listened_ms ASC
                 LIMIT ?"
            );
            let mut p = base_params.clone();
            p.push(Value::Integer(limit));
            self.query_leaderboard_rows(&sql, p, true)?
        };

        let recent_plays =
            self.query_recent_play_rows(&where_sql, base_params, DEFAULT_RECENT_IN_SUMMARY)?;

        Ok(AnalyticsSummary {
            total_plays,
            total_skips,
            total_listened_ms,
            unique_tracks,
            available_sources,
            top_tracks,
            top_artists,
            top_sources,
            skip_shame,
            recent_plays,
        })
    }

    /// Return the most recent non-ignored listening events enriched with canonical track info.
    pub fn list_recent_play_rows(&self, limit: usize) -> Result<Vec<RecentPlayRow>, StorageError> {
        self.query_recent_play_rows("t.is_ignored = 0", Vec::new(), limit.clamp(1, 100))
    }

    /// Compute daily activity heatmap buckets, streaks, and the 24-hour listening clock.
    pub fn query_heatmap_stats(
        &self,
        query: &HeatmapQuery,
        now_unix: i64,
    ) -> Result<HeatmapStats, StorageError> {
        let days = query.days.clamp(7, 365);
        let tz_offset_secs = query
            .tz_offset_mins
            .map(|m| i64::from(m.clamp(-840, 840)) * 60);
        let source_filter = query
            .source_app
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let today_date: String = match tz_offset_secs {
            None => self
                .conn
                .query_row(
                    "SELECT date(?1, 'unixepoch', 'localtime')",
                    params![now_unix],
                    |row| row.get(0),
                )
                .map_err(db_err)?,
            Some(offset_secs) => self
                .conn
                .query_row(
                    "SELECT date(?1 + ?2, 'unixepoch')",
                    params![now_unix, offset_secs],
                    |row| row.get(0),
                )
                .map_err(db_err)?,
        };

        let today_day = parse_ymd_to_epoch_day(&today_date)
            .unwrap_or_else(|| now_unix.div_euclid(86_400));
        let start_day = today_day - i64::from(days - 1);
        let coarse_start_unix = now_unix.saturating_sub(i64::from(days + 2) * 86_400);
        let coarse_end_unix = now_unix.saturating_add(2 * 86_400);

        let (daily_where, daily_base_params) = build_filter_clause(
            Some((coarse_start_unix, Some(coarse_end_unix))),
            source_filter,
        );
        let mut daily_params = Vec::with_capacity(daily_base_params.len() + 1);
        let daily_sql = match tz_offset_secs {
            None => {
                daily_params.extend(daily_base_params);
                format!(
                    "SELECT
                        date(pe.ended_at, 'unixepoch', 'localtime') AS local_date,
                        COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(pe.listened_ms), 0)
                     FROM play_events pe
                     JOIN tracks t_raw ON t_raw.id = pe.track_id
                     JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                     WHERE {daily_where}
                     GROUP BY local_date
                     ORDER BY local_date ASC"
                )
            }
            Some(offset_secs) => {
                daily_params.push(Value::Integer(offset_secs));
                daily_params.extend(daily_base_params);
                format!(
                    "SELECT
                        date(pe.ended_at + ?, 'unixepoch') AS local_date,
                        COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(pe.listened_ms), 0)
                     FROM play_events pe
                     JOIN tracks t_raw ON t_raw.id = pe.track_id
                     JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                     WHERE {daily_where}
                     GROUP BY local_date
                     ORDER BY local_date ASC"
                )
            }
        };

        let mut daily = Vec::new();
        let mut active_epoch_days = Vec::new();
        {
            let mut stmt = self.conn.prepare(&daily_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(daily_params), |row| {
                    let date: Option<String> = row.get(0)?;
                    let play_count: i64 = row.get(1)?;
                    let skip_count: i64 = row.get(2)?;
                    let listened_ms: i64 = row.get(3)?;
                    Ok((date, play_count, skip_count, listened_ms))
                })
                .map_err(db_err)?;
            for row in rows {
                let (Some(date), play_count, skip_count, listened_ms) = row.map_err(db_err)? else {
                    continue;
                };
                let bucket = DailyActivityBucket {
                    date,
                    play_count: play_count.max(0) as u64,
                    skip_count: skip_count.max(0) as u64,
                    listened_ms: listened_ms.max(0) as u64,
                    intensity: 0,
                };
                let Some(day) = parse_ymd_to_epoch_day(&bucket.date) else {
                    continue;
                };
                if day < start_day || day > today_day {
                    continue;
                }
                if bucket.play_count > 0 || bucket.listened_ms > 0 {
                    active_epoch_days.push(day);
                }
                daily.push(bucket);
            }
        }

        assign_heatmap_intensities(&mut daily);
        let active_days = active_epoch_days.len() as u32;
        let (current_streak_days, longest_streak_days) =
            compute_streaks(&active_epoch_days, today_day);

        let (hourly_where, hourly_base_params) =
            build_filter_clause(query.range.bounds(now_unix), source_filter);
        let mut hourly_params = Vec::with_capacity(hourly_base_params.len() + 1);
        let hourly_sql = match tz_offset_secs {
            None => {
                hourly_params.extend(hourly_base_params);
                format!(
                    "SELECT
                        CAST(strftime('%H', pe.ended_at, 'unixepoch', 'localtime') AS INTEGER) AS local_hour,
                        COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(pe.listened_ms), 0)
                     FROM play_events pe
                     JOIN tracks t_raw ON t_raw.id = pe.track_id
                     JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                     WHERE {hourly_where}
                     GROUP BY local_hour
                     ORDER BY local_hour ASC"
                )
            }
            Some(offset_secs) => {
                hourly_params.push(Value::Integer(offset_secs));
                hourly_params.extend(hourly_base_params);
                format!(
                    "SELECT
                        CAST(strftime('%H', pe.ended_at + ?, 'unixepoch') AS INTEGER) AS local_hour,
                        COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(pe.listened_ms), 0)
                     FROM play_events pe
                     JOIN tracks t_raw ON t_raw.id = pe.track_id
                     JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
                     WHERE {hourly_where}
                     GROUP BY local_hour
                     ORDER BY local_hour ASC"
                )
            }
        };

        let mut hourly: Vec<HourlyBucket> = (0..24u8)
            .map(|hour| HourlyBucket {
                hour,
                play_count: 0,
                skip_count: 0,
                listened_ms: 0,
            })
            .collect();
        {
            let mut stmt = self.conn.prepare(&hourly_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(hourly_params), |row| {
                    let hour: Option<i64> = row.get(0)?;
                    let play_count: i64 = row.get(1)?;
                    let skip_count: i64 = row.get(2)?;
                    let listened_ms: i64 = row.get(3)?;
                    Ok((hour, play_count, skip_count, listened_ms))
                })
                .map_err(db_err)?;
            for row in rows {
                let (Some(hour), play_count, skip_count, listened_ms) = row.map_err(db_err)? else {
                    continue;
                };
                if (0..24).contains(&hour) {
                    let bucket = &mut hourly[hour as usize];
                    bucket.play_count = play_count.max(0) as u64;
                    bucket.skip_count = skip_count.max(0) as u64;
                    bucket.listened_ms = listened_ms.max(0) as u64;
                }
            }
        }

        let peak_hour = hourly
            .iter()
            .filter(|b| b.listened_ms > 0 || b.play_count > 0)
            .max_by_key(|b| (b.listened_ms, b.play_count))
            .map(|b| b.hour);
        let chronotype_label = chronotype_for_hour(peak_hour).to_string();

        Ok(HeatmapStats {
            days_window: days,
            today_date,
            active_days,
            current_streak_days,
            longest_streak_days,
            peak_hour,
            chronotype_label,
            daily,
            hourly,
        })
    }

    /// Compute Skip Hall of Shame and zero-skip Certified Bangers for the requested window.
    pub fn query_skip_stats(
        &self,
        query: &SkipStatsQuery,
        now_unix: i64,
    ) -> Result<SkipStats, StorageError> {
        let limit = query.limit.clamp(1, 50) as i64;
        let min_banger_plays = query.min_banger_plays.clamp(1, 50);
        let source_filter = query
            .source_app
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (where_sql, base_params) =
            build_filter_clause(query.range.bounds(now_unix), source_filter);

        let totals_sql = format!(
            "SELECT
                COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN pe.outcome = 'partial' THEN 1 ELSE 0 END), 0),
                COALESCE(CAST(ROUND(AVG(CASE WHEN pe.outcome = 'skipped' THEN pe.listened_ms END)) AS INTEGER), 0)
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}"
        );
        let (total_plays, total_skips, total_partials, avg_skip_ms) = self
            .conn
            .query_row(&totals_sql, params_from_iter(base_params.clone()), |row| {
                let p: i64 = row.get(0)?;
                let s: i64 = row.get(1)?;
                let pt: i64 = row.get(2)?;
                let avg: i64 = row.get(3)?;
                Ok((
                    p.max(0) as u64,
                    s.max(0) as u64,
                    pt.max(0) as u64,
                    avg.max(0) as u64,
                ))
            })
            .map_err(db_err)?;

        let total_events = total_plays
            .saturating_add(total_skips)
            .saturating_add(total_partials);
        let overall_skip_rate_bps = basis_points(total_skips, total_events);

        let shame_sql = format!(
            "SELECT
                t.id,
                t.title,
                t.artist,
                t.art_hash,
                SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END) AS play_count,
                SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END) AS skip_count,
                SUM(CASE WHEN pe.outcome = 'partial' THEN 1 ELSE 0 END) AS partial_count,
                SUM(pe.listened_ms) AS total_listened_ms,
                COALESCE(CAST(ROUND(AVG(CASE WHEN pe.outcome = 'skipped' THEN pe.listened_ms END)) AS INTEGER), 0) AS avg_skip_ms
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}
             GROUP BY t.id
             HAVING skip_count > 0
             ORDER BY skip_count DESC, (play_count + skip_count + partial_count) ASC, avg_skip_ms ASC, t.id ASC
             LIMIT ?"
        );
        let mut shame_params = base_params.clone();
        shame_params.push(Value::Integer(limit));
        let mut hall_of_shame = Vec::new();
        {
            let mut stmt = self.conn.prepare(&shame_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(shame_params), |row| {
                    let play_count = row.get::<_, i64>(4)?.max(0) as u64;
                    let skip_count = row.get::<_, i64>(5)?.max(0) as u64;
                    let partial_count = row.get::<_, i64>(6)?.max(0) as u64;
                    let total_listened_ms = row.get::<_, i64>(7)?.max(0) as u64;
                    let avg_skip_ms = row.get::<_, i64>(8)?.max(0) as u64;
                    let attempts = play_count
                        .saturating_add(skip_count)
                        .saturating_add(partial_count);
                    Ok(SkipTrackRow {
                        track_id: row.get(0)?,
                        title: row.get(1)?,
                        artist: row.get(2)?,
                        art_hash: row.get(3)?,
                        play_count,
                        skip_count,
                        partial_count,
                        total_listened_ms,
                        avg_skip_ms,
                        skip_rate_bps: basis_points(skip_count, attempts),
                    })
                })
                .map_err(db_err)?;
            for row in rows {
                hall_of_shame.push(row.map_err(db_err)?);
            }
        }

        let banger_order = match query.rank_by {
            RankBy::Plays => "play_count DESC, total_listened_ms DESC, t.id ASC",
            RankBy::DurationMs => "total_listened_ms DESC, play_count DESC, t.id ASC",
        };
        let bangers_sql = format!(
            "SELECT
                t.id,
                t.title,
                t.artist,
                t.art_hash,
                SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END) AS play_count,
                SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END) AS skip_count,
                SUM(pe.listened_ms) AS total_listened_ms
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}
             GROUP BY t.id
             HAVING skip_count = 0 AND play_count >= ?
             ORDER BY {banger_order}
             LIMIT ?"
        );
        let mut banger_params = base_params;
        banger_params.push(Value::Integer(min_banger_plays as i64));
        banger_params.push(Value::Integer(limit));
        let mut certified_bangers = Vec::new();
        {
            let mut stmt = self.conn.prepare(&bangers_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(banger_params), |row| {
                    Ok(BangerTrackRow {
                        track_id: row.get(0)?,
                        title: row.get(1)?,
                        artist: row.get(2)?,
                        art_hash: row.get(3)?,
                        play_count: row.get::<_, i64>(4)?.max(0) as u64,
                        total_listened_ms: row.get::<_, i64>(6)?.max(0) as u64,
                    })
                })
                .map_err(db_err)?;
            for row in rows {
                certified_bangers.push(row.map_err(db_err)?);
            }
        }

        Ok(SkipStats {
            total_plays,
            total_skips,
            total_partials,
            overall_skip_rate_bps,
            avg_skip_ms,
            min_banger_plays,
            hall_of_shame,
            certified_bangers,
        })
    }

    /// Detect weekly hyperfixation spikes against a 28-day baseline and back-to-back repeat loops.
    pub fn query_loop_stats(
        &self,
        query: &LoopStatsQuery,
        now_unix: i64,
    ) -> Result<LoopStats, StorageError> {
        let limit = query.limit.clamp(1, 25);
        let min_recent_plays = query.min_recent_plays.clamp(2, 50);
        let min_streak = query.min_streak.clamp(2, 20);
        let source_filter = query
            .source_app
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let recent_start = now_unix.saturating_sub(7 * 86_400);
        let baseline_start = now_unix.saturating_sub(35 * 86_400);

        let (earliest_where, earliest_params) = build_filter_clause(None, source_filter);
        let earliest_sql = format!(
            "SELECT MIN(pe.ended_at)
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {earliest_where}"
        );
        let earliest_ts: Option<i64> = self
            .conn
            .query_row(&earliest_sql, params_from_iter(earliest_params), |row| {
                row.get(0)
            })
            .map_err(db_err)?;
        let baseline_days_available = match earliest_ts {
            Some(min_ts) if min_ts < recent_start => {
                ((recent_start.saturating_sub(min_ts).saturating_add(86_399)) / 86_400).clamp(0, 28)
                    as u32
            }
            _ => 0,
        };

        let (hyp_where, hyp_base_params) =
            build_filter_clause(Some((baseline_start, Some(now_unix))), source_filter);
        let hyp_sql = format!(
            "SELECT
                t.id,
                t.title,
                t.artist,
                t.art_hash,
                COALESCE(SUM(CASE WHEN pe.ended_at >= ? THEN 1 ELSE 0 END), 0) AS recent_plays,
                COALESCE(SUM(CASE WHEN pe.ended_at >= ? THEN pe.listened_ms ELSE 0 END), 0) AS recent_listened_ms,
                COALESCE(SUM(CASE WHEN pe.ended_at < ? THEN 1 ELSE 0 END), 0) AS baseline_plays
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {hyp_where} AND pe.outcome = 'played'
             GROUP BY t.id
             HAVING recent_plays >= ?"
        );
        let mut hyp_params = Vec::with_capacity(hyp_base_params.len() + 4);
        hyp_params.push(Value::Integer(recent_start));
        hyp_params.push(Value::Integer(recent_start));
        hyp_params.push(Value::Integer(recent_start));
        hyp_params.extend(hyp_base_params);
        hyp_params.push(Value::Integer(min_recent_plays as i64));

        let mut hyperfixations = Vec::new();
        {
            let mut stmt = self.conn.prepare(&hyp_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(hyp_params), |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?.max(0) as u64,
                        row.get::<_, i64>(5)?.max(0) as u64,
                        row.get::<_, i64>(6)?.max(0) as u64,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                let (track_id, title, artist, art_hash, recent_plays, recent_listened_ms, baseline_plays) =
                    row.map_err(db_err)?;
                if baseline_plays > 0 {
                    // Normalize against actual baseline days available (require >= 7d for spike ratio).
                    if baseline_days_available >= 7 {
                        let denom = (baseline_plays as u128) * 7;
                        let mult_x10 = ((recent_plays as u128)
                            * (baseline_days_available as u128)
                            * 10
                            + denom / 2)
                            / denom;
                        let mult_x10 = mult_x10.min(u32::MAX as u128) as u32;
                        if mult_x10 >= 20 {
                            hyperfixations.push(HyperfixationRow {
                                track_id,
                                title,
                                artist,
                                art_hash,
                                kind: HyperfixationKind::Spike,
                                recent_plays,
                                baseline_plays,
                                recent_listened_ms,
                                multiplier_x10: Some(mult_x10),
                            });
                        }
                    }
                } else if recent_plays >= min_recent_plays.max(5) {
                    hyperfixations.push(HyperfixationRow {
                        track_id,
                        title,
                        artist,
                        art_hash,
                        kind: HyperfixationKind::NewObsession,
                        recent_plays,
                        baseline_plays,
                        recent_listened_ms,
                        multiplier_x10: None,
                    });
                }
            }
        }

        hyperfixations.sort_by(|a, b| match (a.kind, b.kind) {
            (HyperfixationKind::Spike, HyperfixationKind::NewObsession) => std::cmp::Ordering::Less,
            (HyperfixationKind::NewObsession, HyperfixationKind::Spike) => {
                std::cmp::Ordering::Greater
            }
            (HyperfixationKind::Spike, HyperfixationKind::Spike) => b
                .multiplier_x10
                .unwrap_or(0)
                .cmp(&a.multiplier_x10.unwrap_or(0))
                .then_with(|| b.recent_plays.cmp(&a.recent_plays))
                .then_with(|| b.recent_listened_ms.cmp(&a.recent_listened_ms)),
            (HyperfixationKind::NewObsession, HyperfixationKind::NewObsession) => b
                .recent_plays
                .cmp(&a.recent_plays)
                .then_with(|| b.recent_listened_ms.cmp(&a.recent_listened_ms)),
        });
        hyperfixations.truncate(limit);

        // Stream events newest -> oldest so interleaved skips/partials break consecutive streaks
        // without allocating a 25k-element Vec of owned metadata strings.
        let (loop_where, mut loop_params) =
            build_filter_clause(query.range.bounds(now_unix), source_filter);
        let loop_sql = format!(
            "SELECT
                t.id,
                t.title,
                t.artist,
                t.art_hash,
                pe.started_at,
                pe.ended_at,
                pe.listened_ms,
                pe.outcome
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {loop_where}
             ORDER BY pe.ended_at DESC, pe.id DESC
             LIMIT ?"
        );
        loop_params.push(Value::Integer(MAX_LOOP_SCAN_EVENTS));

        let mut loop_streaks = Vec::new();
        let mut current: Option<LoopStreakRow> = None;
        {
            let mut stmt = self.conn.prepare(&loop_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(loop_params), |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?.max(0) as u64,
                        row.get::<_, String>(7)?,
                    ))
                })
                .map_err(db_err)?;
            for row in rows {
                let (track_id, title, artist, art_hash, started_at, ended_at, listened_ms, outcome) =
                    row.map_err(db_err)?;
                if outcome != "played" {
                    if let Some(finished) = current.take()
                        && finished.streak_count >= min_streak
                    {
                        loop_streaks.push(finished);
                    }
                    continue;
                }

                let continues = current.as_ref().is_some_and(|cur| {
                    cur.track_id == track_id
                        && cur.started_at_unix.saturating_sub(ended_at) <= LOOP_GAP_GRACE_SECS
                });
                if continues {
                    if let Some(cur) = current.as_mut() {
                        cur.streak_count = cur.streak_count.saturating_add(1);
                        cur.total_listened_ms = cur.total_listened_ms.saturating_add(listened_ms);
                        cur.started_at_unix = cur.started_at_unix.min(started_at);
                    }
                } else {
                    if let Some(finished) = current.take()
                        && finished.streak_count >= min_streak
                    {
                        loop_streaks.push(finished);
                    }
                    current = Some(LoopStreakRow {
                        track_id,
                        title,
                        artist,
                        art_hash,
                        streak_count: 1,
                        total_listened_ms: listened_ms,
                        started_at_unix: started_at,
                        ended_at_unix: ended_at,
                    });
                }
            }
        }
        if let Some(finished) = current
            && finished.streak_count >= min_streak
        {
            loop_streaks.push(finished);
        }

        loop_streaks.sort_by(|a, b| {
            b.streak_count
                .cmp(&a.streak_count)
                .then_with(|| b.ended_at_unix.cmp(&a.ended_at_unix))
        });
        loop_streaks.truncate(limit);

        Ok(LoopStats {
            baseline_days_available,
            hyperfixations,
            loop_streaks,
        })
    }

    /// Compute exact per-source ratios across all apps for the requested time window.
    pub fn query_source_split(
        &self,
        query: &SourceSplitQuery,
        now_unix: i64,
    ) -> Result<SourceSplitStats, StorageError> {
        let limit = query.limit.clamp(1, 50) as i64;
        // Intentionally omit source filter so full cross-app breakdown is always visible.
        let (where_sql, base_params) = build_filter_clause(query.range.bounds(now_unix), None);

        let totals_sql = format!(
            "SELECT
                COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(pe.listened_ms), 0)
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}"
        );
        let (total_plays, total_listened_ms) = self
            .conn
            .query_row(&totals_sql, params_from_iter(base_params.clone()), |row| {
                let p: i64 = row.get(0)?;
                let ms: i64 = row.get(1)?;
                Ok((p.max(0) as u64, ms.max(0) as u64))
            })
            .map_err(db_err)?;

        let order_sql = match query.rank_by {
            RankBy::Plays => "play_count DESC, total_listened_ms DESC, pe.source_app ASC",
            RankBy::DurationMs => "total_listened_ms DESC, play_count DESC, pe.source_app ASC",
        };
        let split_sql = format!(
            "SELECT
                pe.source_app,
                COALESCE(SUM(CASE WHEN pe.outcome = 'played' THEN 1 ELSE 0 END), 0) AS play_count,
                COALESCE(SUM(CASE WHEN pe.outcome = 'skipped' THEN 1 ELSE 0 END), 0) AS skip_count,
                COALESCE(SUM(pe.listened_ms), 0) AS total_listened_ms
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}
             GROUP BY pe.source_app
             HAVING play_count > 0 OR total_listened_ms > 0
             ORDER BY {order_sql}
             LIMIT ?"
        );
        let mut params = base_params;
        params.push(Value::Integer(limit));

        let mut sources = Vec::new();
        {
            let mut stmt = self.conn.prepare(&split_sql).map_err(db_err)?;
            let rows = stmt
                .query_map(params_from_iter(params), |row| {
                    let source_app: String = row.get(0)?;
                    let play_count = row.get::<_, i64>(1)?.max(0) as u64;
                    let skip_count = row.get::<_, i64>(2)?.max(0) as u64;
                    let listened_ms = row.get::<_, i64>(3)?.max(0) as u64;
                    Ok(SourceShareRow {
                        source_app,
                        play_count,
                        skip_count,
                        total_listened_ms: listened_ms,
                        play_share_bps: basis_points(play_count, total_plays),
                        duration_share_bps: basis_points(listened_ms, total_listened_ms),
                    })
                })
                .map_err(db_err)?;
            for row in rows {
                sources.push(row.map_err(db_err)?);
            }
        }

        Ok(SourceSplitStats {
            total_plays,
            total_listened_ms,
            sources,
        })
    }

    fn query_leaderboard_rows(
        &self,
        sql: &str,
        params: Vec<Value>,
        include_secondary: bool,
    ) -> Result<Vec<LeaderboardRow>, StorageError> {
        let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
        let rows = stmt
            .query_map(params_from_iter(params), |row| {
                let track_id: Option<i64> = row.get(0)?;
                let label: String = row.get(1)?;
                let secondary: Option<String> = if include_secondary {
                    row.get(2)?
                } else {
                    None
                };
                let play_count: i64 = row.get(3)?;
                let skip_count: i64 = row.get(4)?;
                let total_listened_ms: i64 = row.get(5)?;
                let art_hash: Option<String> = row.get(6)?;
                Ok(LeaderboardRow {
                    track_id,
                    label,
                    secondary,
                    play_count: play_count.max(0) as u64,
                    skip_count: skip_count.max(0) as u64,
                    total_listened_ms: total_listened_ms.max(0) as u64,
                    art_hash,
                })
            })
            .map_err(db_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    fn query_recent_play_rows(
        &self,
        where_sql: &str,
        mut params: Vec<Value>,
        limit: usize,
    ) -> Result<Vec<RecentPlayRow>, StorageError> {
        let sql = format!(
            "SELECT
                pe.id,
                t.id,
                t.title,
                t.artist,
                pe.source_app,
                pe.outcome,
                pe.listened_ms,
                pe.ended_at,
                t.art_hash
             FROM play_events pe
             JOIN tracks t_raw ON t_raw.id = pe.track_id
             JOIN tracks t ON t.id = COALESCE(t_raw.merged_into_track_id, t_raw.id)
             WHERE {where_sql}
             ORDER BY pe.ended_at DESC, pe.id DESC
             LIMIT ?"
        );
        params.push(Value::Integer(limit as i64));

        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(params_from_iter(params), |row| {
                let outcome_raw: String = row.get(5)?;
                let listened_ms: i64 = row.get(6)?;
                Ok(RecentPlayRow {
                    event_id: row.get(0)?,
                    track_id: row.get(1)?,
                    title: row.get(2)?,
                    artist: row.get(3)?,
                    source_app: row.get(4)?,
                    outcome: PlayOutcome::parse(&outcome_raw).unwrap_or(PlayOutcome::Partial),
                    listened_ms: listened_ms.max(0) as u64,
                    ended_at_unix: row.get(7)?,
                    art_hash: row.get(8)?,
                })
            })
            .map_err(db_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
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
                    i64::try_from(event.listened_ms).unwrap_or(i64::MAX),
                    event
                        .track_duration_ms
                        .map(|v| i64::try_from(v).unwrap_or(i64::MAX)),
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
            .query_map(params![limit as i64], row_to_play_event)
            .map_err(db_err)?;

        let mut events = Vec::new();
        for row in rows {
            events.push(row.map_err(db_err)?);
        }
        Ok(events)
    }
}

fn build_filter_clause(
    bounds: Option<(i64, Option<i64>)>,
    source_filter: Option<&str>,
) -> (String, Vec<Value>) {
    let mut clauses = vec!["t.is_ignored = 0".to_string()];
    let mut values = Vec::new();

    if let Some((start_unix, end_unix)) = bounds {
        clauses.push("pe.ended_at >= ?".to_string());
        values.push(Value::Integer(start_unix));
        if let Some(end) = end_unix {
            clauses.push("pe.ended_at <= ?".to_string());
            values.push(Value::Integer(end));
        }
    }

    if let Some(source) = source_filter {
        clauses.push("pe.source_app = ?".to_string());
        values.push(Value::Text(source.to_string()));
    }

    (clauses.join(" AND "), values)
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

fn row_to_play_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlayEvent> {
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
}

fn row_to_source_rule(row: &rusqlite::Row<'_>) -> rusqlite::Result<SourceRule> {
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
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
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
    use crate::analytics::TimeRange;

    fn seed_session(
        store: &mut SqliteStore,
        source: &str,
        title: &str,
        artist: &str,
        ended_at: i64,
        listened_ms: u64,
        outcome: PlayOutcome,
    ) -> CanonicalTrack {
        let (track, _) = store
            .record_completed_session(&CompletedSession {
                source_app: source.to_string(),
                raw_title: title.to_string(),
                raw_artist: artist.to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: ended_at.saturating_sub((listened_ms / 1000) as i64),
                ended_at_unix: ended_at,
                listened_ms,
                track_duration_ms: Some(240_000),
                outcome,
            })
            .unwrap();
        track
    }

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

    #[test]
    fn analytics_respects_range_rank_source_ignore_and_merge() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let now = 2_000_000;

        // Track A: 2 short plays (today) on Spotify -> wins by play count.
        let a = seed_session(&mut store, "Spotify.exe", "Short Song", "Artist A", now - 100, 35_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "Short Song", "Artist A", now - 200, 35_000, PlayOutcome::Played);
        // Track A duplicate merged into Track A -> counts retroactively!
        let a_dup = seed_session(&mut store, "Chrome", "Short Song Alt", "Artist A", now - 300, 40_000, PlayOutcome::Played);
        store
            .conn
            .execute(
                "UPDATE tracks SET merged_into_track_id = ?1 WHERE id = ?2",
                params![a.id, a_dup.id],
            )
            .unwrap();

        // Track B: 1 long play (today) on Chrome -> wins by duration.
        seed_session(&mut store, "Chrome", "Epic Track", "Artist B", now - 400, 600_000, PlayOutcome::Played);

        // Track C: old play (10 days ago) -> excluded from Today and Last7Days.
        seed_session(&mut store, "Spotify.exe", "Old Favorite", "Artist C", now - 10 * 86_400, 180_000, PlayOutcome::Played);

        // Track D: skipped twice.
        seed_session(&mut store, "Spotify.exe", "Skipper", "Artist D", now - 50, 5_000, PlayOutcome::Skipped);
        seed_session(&mut store, "Spotify.exe", "Skipper", "Artist D", now - 60, 7_000, PlayOutcome::Skipped);

        // Track E: ignored -> excluded from everything.
        let ignored = seed_session(&mut store, "Chrome", "Not Music", "Podcast Host", now - 30, 900_000, PlayOutcome::Played);
        store
            .conn
            .execute("UPDATE tracks SET is_ignored = 1 WHERE id = ?1", params![ignored.id])
            .unwrap();

        // Rank by Plays (Today).
        let by_plays = store
            .query_analytics(
                &LeaderboardQuery {
                    range: TimeRange::Today,
                    rank_by: RankBy::Plays,
                    limit: 10,
                    source_app: None,
                },
                now,
            )
            .unwrap();
        assert_eq!(by_plays.total_plays, 4);
        assert_eq!(by_plays.total_skips, 2);
        assert_eq!(by_plays.unique_tracks, 2);
        assert_eq!(by_plays.available_sources, vec!["Chrome", "Spotify.exe"]);
        assert_eq!(by_plays.top_tracks[0].label, "Short Song");
        assert_eq!(by_plays.top_tracks[0].play_count, 3);
        assert_eq!(by_plays.top_tracks[0].total_listened_ms, 110_000);
        assert_eq!(by_plays.skip_shame[0].label, "Skipper");
        assert_eq!(by_plays.skip_shame[0].skip_count, 2);
        assert!(by_plays.recent_plays.iter().all(|r| r.title != "Not Music"));

        // Rank by Duration (Today).
        let by_dur = store
            .query_analytics(
                &LeaderboardQuery {
                    range: TimeRange::Today,
                    rank_by: RankBy::DurationMs,
                    limit: 10,
                    source_app: None,
                },
                now,
            )
            .unwrap();
        assert_eq!(by_dur.top_tracks[0].label, "Epic Track");
        assert_eq!(by_dur.top_tracks[0].total_listened_ms, 600_000);

        // Source filter (Chrome only, AllTime).
        let chrome_only = store
            .query_analytics(
                &LeaderboardQuery {
                    range: TimeRange::AllTime,
                    rank_by: RankBy::Plays,
                    limit: 10,
                    source_app: Some("Chrome".to_string()),
                },
                now,
            )
            .unwrap();
        assert_eq!(chrome_only.total_plays, 2);
        assert_eq!(chrome_only.top_sources.len(), 1);
        assert_eq!(chrome_only.top_sources[0].label, "Chrome");

        // AllTime includes old track.
        let all_time = store
            .query_analytics(
                &LeaderboardQuery {
                    range: TimeRange::AllTime,
                    rank_by: RankBy::Plays,
                    limit: 10,
                    source_app: None,
                },
                now,
            )
            .unwrap();
        assert_eq!(all_time.total_plays, 5);
        assert_eq!(all_time.unique_tracks, 3);

        // Custom window capturing only the old track.
        let custom = store
            .query_analytics(
                &LeaderboardQuery {
                    range: TimeRange::Custom {
                        start_unix: now - 11 * 86_400,
                        end_unix: now - 9 * 86_400,
                    },
                    rank_by: RankBy::Plays,
                    limit: 10,
                    source_app: None,
                },
                now,
            )
            .unwrap();
        assert_eq!(custom.total_plays, 1);
        assert_eq!(custom.top_tracks[0].label, "Old Favorite");
    }

    #[test]
    fn merge_tracks_flattens_chains_and_rejects_self_merge() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let now = 3_000_000;

        let a = seed_session(&mut store, "Spotify.exe", "Song A", "Artist", now - 30, 40_000, PlayOutcome::Played);
        let b = seed_session(&mut store, "Chrome", "Song B", "Artist", now - 20, 50_000, PlayOutcome::Played);
        let c = seed_session(&mut store, "Edge", "Song C", "Artist", now - 10, 60_000, PlayOutcome::Played);

        assert!(store.merge_tracks(a.id, a.id).is_err());

        // Merge A -> B, then B -> C. A must flatten directly to C.
        store.merge_tracks(a.id, b.id).unwrap();
        store.merge_tracks(b.id, c.id).unwrap();

        let a_after = store.get_track(a.id).unwrap().unwrap();
        let b_after = store.get_track(b.id).unwrap().unwrap();
        assert_eq!(a_after.merged_into_track_id, Some(c.id));
        assert_eq!(b_after.merged_into_track_id, Some(c.id));

        // Cycle attempt C -> A must fail because A's root is C.
        assert!(store.merge_tracks(c.id, a.id).is_err());

        let summary = store
            .query_analytics(
                &LeaderboardQuery {
                    range: TimeRange::AllTime,
                    rank_by: RankBy::Plays,
                    limit: 10,
                    source_app: None,
                },
                now,
            )
            .unwrap();
        assert_eq!(summary.top_tracks.len(), 1);
        assert_eq!(summary.top_tracks[0].track_id, Some(c.id));
        assert_eq!(summary.top_tracks[0].play_count, 3);
        assert_eq!(summary.top_tracks[0].total_listened_ms, 150_000);
    }

    #[test]
    fn merge_tracks_returns_typed_invalid_input_and_not_found_errors() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let a = seed_session(&mut store, "Spotify.exe", "One", "Artist", 100, 40_000, PlayOutcome::Played);
        let b = seed_session(&mut store, "Chrome", "Two", "Artist", 120, 40_000, PlayOutcome::Played);

        assert!(matches!(
            store.merge_tracks(a.id, a.id),
            Err(StorageError::InvalidInput(_))
        ));
        assert!(matches!(
            store.merge_tracks(999, a.id),
            Err(StorageError::NotFound(_))
        ));
        assert!(matches!(
            store.merge_tracks(a.id, 999),
            Err(StorageError::NotFound(_))
        ));

        store.merge_tracks(a.id, b.id).unwrap();
        assert!(matches!(
            store.merge_tracks(b.id, a.id),
            Err(StorageError::InvalidInput(_))
        ));
    }

    #[test]
    fn hygiene_rules_and_export_snapshot_preserve_raw_history() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let a = seed_session(&mut store, "Spotify.exe", "100% Pure", "Alpha_Band", 100, 45_000, PlayOutcome::Played);
        let b = seed_session(&mut store, "Chrome", "100% Pure Alt", "Alpha_Band", 200, 35_000, PlayOutcome::Played);
        let c = seed_session(&mut store, "Edge", "Video Essay", "Host", 300, 60_000, PlayOutcome::Played);

        assert_eq!(store.count_tracks().unwrap(), 3);

        // Ignore / restore round-trip. Ignored track is excluded from active count_tracks().
        assert_eq!(store.set_track_ignored(999, true).unwrap(), None);
        let updated = store.set_track_ignored(c.id, true).unwrap().unwrap();
        assert!(updated.is_ignored);
        assert_eq!(store.count_tracks().unwrap(), 2);
        let ignored = store.list_ignored_tracks().unwrap();
        assert_eq!(ignored.len(), 1);
        assert_eq!(ignored[0].id, c.id);

        // Merge / list_merged / unmerge round-trip.
        store.merge_tracks(b.id, a.id).unwrap();
        assert_eq!(store.count_tracks().unwrap(), 1);
        let merged = store.list_merged_tracks().unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].source_id, b.id);
        assert_eq!(merged[0].target_id, a.id);

        // Active track search escapes LIKE wildcards `%` and `_`.
        let found_pct = store.list_active_tracks(Some("100%"), 50).unwrap();
        assert_eq!(found_pct.len(), 1);
        assert_eq!(found_pct[0].id, a.id);
        let found_underscore = store.list_active_tracks(Some("alpha_"), 50).unwrap();
        assert_eq!(found_underscore.len(), 1);
        let miss_wildcard = store.list_active_tracks(Some("100X"), 50).unwrap();
        assert!(miss_wildcard.is_empty());

        // Source rules list & case-insensitive lookup/upsert/delete.
        let r1 = SourceRule {
            source_app: "Spotify.exe".to_string(),
            mode: SourceRuleMode::Track,
            max_duration_secs: None,
            min_duration_secs: None,
        };
        let r2 = SourceRule {
            source_app: "Chrome".to_string(),
            mode: SourceRuleMode::Filter,
            max_duration_secs: Some(600),
            min_duration_secs: Some(30),
        };
        store.upsert_source_rule(&r1).unwrap();
        store.upsert_source_rule(&r2).unwrap();
        assert_eq!(store.get_source_rule("chrome").unwrap(), Some(r2.clone()));

        let r2_updated = SourceRule {
            source_app: "chrome".to_string(),
            mode: SourceRuleMode::Ignore,
            max_duration_secs: None,
            min_duration_secs: None,
        };
        store.upsert_source_rule(&r2_updated).unwrap();
        let rules = store.list_source_rules().unwrap();
        assert_eq!(rules, vec![r2_updated, r1.clone()]);
        assert!(store.delete_source_rule("CHROME").unwrap());
        assert!(!store.delete_source_rule("Chrome").unwrap());

        // Snapshot keeps all 3 raw events and tracks intact.
        let snap = store.export_snapshot().unwrap();
        assert_eq!(snap.schema_version, 1);
        assert_eq!(snap.tracks.len(), 3);
        assert_eq!(snap.play_events.len(), 3);
        assert_eq!(snap.source_rules, vec![r1]);

        assert!(store.unmerge_track(b.id).unwrap());
        assert!(!store.unmerge_track(b.id).unwrap());
        assert!(store.list_merged_tracks().unwrap().is_empty());
        assert_eq!(store.count_tracks().unwrap(), 2);

        let restored = store.set_track_ignored(c.id, false).unwrap().unwrap();
        assert!(!restored.is_ignored);
        assert!(store.list_ignored_tracks().unwrap().is_empty());
        assert_eq!(store.count_tracks().unwrap(), 3);
    }

    #[test]
    fn query_heatmap_stats_buckets_days_streaks_and_24h_clock() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        // 2026-01-10T12:00:00Z
        let now = 1_768_046_400;
        let day = 86_400;

        // Plays on day-2, day-1, and today (3-day streak ending today).
        seed_session(&mut store, "Spotify.exe", "Morning Track", "Artist A", now - 2 * day, 60_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "Afternoon Track", "Artist A", now - day, 120_000, PlayOutcome::Played);
        // At 03:00 UTC on today -> hour 3 in UTC, hour 11 in UTC+8 (+480 mins).
        let today_03_utc = 1_768_014_000;
        seed_session(&mut store, "Spotify.exe", "Owl Track", "Artist A", today_03_utc, 300_000, PlayOutcome::Played);
        // Earlier isolated 4-day streak (day-10..=day-7) -> longest = 4, current = 3.
        for d in [10, 9, 8, 7] {
            seed_session(&mut store, "Chrome", "Old Streak", "Artist B", now - d * day, 90_000, PlayOutcome::Played);
        }
        // Ignored track must not affect heatmap or peak hour.
        let ign = seed_session(&mut store, "Chrome", "Podcast", "Host", today_03_utc + 3600, 9_000_000, PlayOutcome::Played);
        store.set_track_ignored(ign.id, true).unwrap();

        // Deterministic UTC (offset 0).
        let utc_stats = store
            .query_heatmap_stats(
                &HeatmapQuery {
                    days: 30,
                    range: TimeRange::Today,
                    source_app: None,
                    tz_offset_mins: Some(0),
                },
                now,
            )
            .unwrap();
        assert_eq!(utc_stats.today_date, "2026-01-10");
        assert_eq!(utc_stats.days_window, 30);
        assert_eq!(utc_stats.active_days, 7);
        assert_eq!(utc_stats.current_streak_days, 3);
        assert_eq!(utc_stats.longest_streak_days, 4);
        assert_eq!(utc_stats.hourly.len(), 24);
        assert_eq!(utc_stats.peak_hour, Some(3));
        assert_eq!(utc_stats.chronotype_label, "Late-Night Owl");
        assert_eq!(utc_stats.hourly[3].play_count, 1);

        // Positive offset shifts 03:00 UTC to 11:00 local (Daytime Listener).
        let plus8 = store
            .query_heatmap_stats(
                &HeatmapQuery {
                    days: 30,
                    range: TimeRange::Today,
                    source_app: None,
                    tz_offset_mins: Some(480),
                },
                now,
            )
            .unwrap();
        assert_eq!(plus8.peak_hour, Some(11));
        assert_eq!(plus8.chronotype_label, "Daytime Listener");

        // Localtime mode executes cleanly and returns 24 hourly buckets.
        let local_stats = store
            .query_heatmap_stats(
                &HeatmapQuery {
                    days: 30,
                    range: TimeRange::AllTime,
                    source_app: None,
                    tz_offset_mins: None,
                },
                now,
            )
            .unwrap();
        assert_eq!(local_stats.hourly.len(), 24);
        assert_eq!(local_stats.today_date.len(), 10);
        assert!(local_stats.peak_hour.is_some());
        assert_eq!(local_stats.active_days, 7);
    }

    #[test]
    fn query_skip_stats_separates_shame_and_certified_bangers() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let now = 5_000_000;

        // Track A: 3 plays, 0 skips (including merged duplicate) -> certified banger.
        let a = seed_session(&mut store, "Spotify.exe", "Banger", "Artist A", now - 10, 180_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "Banger", "Artist A", now - 20, 180_000, PlayOutcome::Played);
        let a_dup = seed_session(&mut store, "Chrome", "Banger Live Alt", "Artist A", now - 30, 180_000, PlayOutcome::Played);
        store.merge_tracks(a_dup.id, a.id).unwrap();

        // Track B: 2 plays, 0 skips -> excluded when min_banger_plays = 3.
        seed_session(&mut store, "Spotify.exe", "Almost Banger", "Artist B", now - 40, 180_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "Almost Banger", "Artist B", now - 50, 180_000, PlayOutcome::Played);

        // Track C: 1 play, 3 skips, 1 partial -> Hall of Shame, NOT a banger.
        seed_session(&mut store, "Spotify.exe", "Skipfest", "Artist C", now - 60, 180_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "Skipfest", "Artist C", now - 70, 4_000, PlayOutcome::Skipped);
        seed_session(&mut store, "Spotify.exe", "Skipfest", "Artist C", now - 80, 6_000, PlayOutcome::Skipped);
        seed_session(&mut store, "Spotify.exe", "Skipfest", "Artist C", now - 90, 8_000, PlayOutcome::Skipped);
        seed_session(&mut store, "Spotify.exe", "Skipfest", "Artist C", now - 100, 20_000, PlayOutcome::Partial);

        // Track D: ignored skipped track -> excluded entirely.
        let d = seed_session(&mut store, "Chrome", "Ignored Ad", "Nobody", now - 110, 2_000, PlayOutcome::Skipped);
        store.set_track_ignored(d.id, true).unwrap();

        let stats = store
            .query_skip_stats(
                &SkipStatsQuery {
                    range: TimeRange::AllTime,
                    rank_by: RankBy::Plays,
                    source_app: None,
                    limit: 10,
                    min_banger_plays: 3,
                },
                now,
            )
            .unwrap();
        assert_eq!(stats.total_plays, 6);
        assert_eq!(stats.total_skips, 3);
        assert_eq!(stats.total_partials, 1);
        assert_eq!(stats.overall_skip_rate_bps, 3_000);
        assert_eq!(stats.avg_skip_ms, 6_000);
        assert_eq!(stats.hall_of_shame.len(), 1);
        assert_eq!(stats.hall_of_shame[0].title, "Skipfest");
        assert_eq!(stats.hall_of_shame[0].skip_count, 3);
        assert_eq!(stats.hall_of_shame[0].skip_rate_bps, 6_000);
        assert_eq!(stats.hall_of_shame[0].avg_skip_ms, 6_000);
        assert_eq!(stats.certified_bangers.len(), 1);
        assert_eq!(stats.certified_bangers[0].track_id, a.id);
        assert_eq!(stats.certified_bangers[0].play_count, 3);
    }

    #[test]
    fn query_loop_stats_detects_spikes_new_obsessions_and_repeat_streaks() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let now = 10_000_000;
        let day = 86_400;

        // Track A: 4 baseline plays across 28d (1/wk avg) and 4 recent plays -> 4.0x spike!
        for i in 0..4 {
            seed_session(&mut store, "Spotify.exe", "Spike Song", "Artist A", now - (10 + i * 5) * day, 180_000, PlayOutcome::Played);
        }
        let spike_track = seed_session(&mut store, "Spotify.exe", "Spike Song", "Artist A", now - 2 * day, 180_000, PlayOutcome::Played);
        // Back-to-back repeat streak of 3 plays within <= 300s gap (including a merged duplicate).
        let t_base = now - 3_600;
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Spike Song".to_string(),
                raw_artist: "Artist A".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base,
                ended_at_unix: t_base + 180,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();
        let (spike_dup, _) = store
            .record_completed_session(&CompletedSession {
                source_app: "Chrome".to_string(),
                raw_title: "Spike Song Alt".to_string(),
                raw_artist: "Artist A".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base + 240, // 60s gap
                ended_at_unix: t_base + 420,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();
        store.merge_tracks(spike_dup.id, spike_track.id).unwrap();
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Spike Song".to_string(),
                raw_artist: "Artist A".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base + 600, // 180s gap <= 300s
                ended_at_unix: t_base + 780,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();

        // Interleaved skip breaks consecutive streak even within <= 300s gap.
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Interrupted Song".to_string(),
                raw_artist: "Artist Z".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base - 4_000,
                ended_at_unix: t_base - 3_820,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Interleaved Skip".to_string(),
                raw_artist: "Other".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base - 3_810,
                ended_at_unix: t_base - 3_805,
                listened_ms: 5_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Skipped,
            })
            .unwrap();
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Interrupted Song".to_string(),
                raw_artist: "Artist Z".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base - 3_800,
                ended_at_unix: t_base - 3_620,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Interrupted Song".to_string(),
                raw_artist: "Artist Z".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base - 3_600,
                ended_at_unix: t_base - 3_420,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();

        // Gap > 300s breaks streak: these two should NOT join the previous 3.
        store
            .record_completed_session(&CompletedSession {
                source_app: "Spotify.exe".to_string(),
                raw_title: "Spike Song".to_string(),
                raw_artist: "Artist A".to_string(),
                raw_album: None,
                art_hash: None,
                started_at_unix: t_base + 1_200, // 420s gap > 300s
                ended_at_unix: t_base + 1_380,
                listened_ms: 180_000,
                track_duration_ms: Some(180_000),
                outcome: PlayOutcome::Played,
            })
            .unwrap();

        // Track B: 0 baseline plays, 5 recent plays spaced apart -> NewObsession.
        for i in 0..5 {
            seed_session(&mut store, "Spotify.exe", "New Obsession", "Artist B", now - (i + 1) * day, 150_000, PlayOutcome::Played);
        }

        // Track C: 12 baseline plays (3/wk avg), 4 recent plays (1.3x) -> NOT a spike.
        for i in 0..12 {
            seed_session(&mut store, "Spotify.exe", "Steady Track", "Artist C", now - (8 + i) * day, 180_000, PlayOutcome::Played);
        }
        for i in 0..4 {
            seed_session(&mut store, "Spotify.exe", "Steady Track", "Artist C", now - (i + 1) * day - 10_000, 180_000, PlayOutcome::Played);
        }

        let stats = store
            .query_loop_stats(
                &LoopStatsQuery {
                    range: TimeRange::Last7Days,
                    source_app: None,
                    limit: 10,
                    min_recent_plays: 4,
                    min_streak: 3,
                },
                now,
            )
            .unwrap();
        assert_eq!(stats.baseline_days_available, 18);
        assert_eq!(stats.hyperfixations.len(), 2);
        assert_eq!(stats.hyperfixations[0].kind, HyperfixationKind::Spike);
        assert_eq!(stats.hyperfixations[0].title, "Spike Song");
        assert_eq!(stats.hyperfixations[0].recent_plays, 5);
        assert_eq!(stats.hyperfixations[0].baseline_plays, 4);
        // 5 recent vs (4 baseline / 18 days * 7 days = 1.56/wk) -> 3.2x (32).
        assert_eq!(stats.hyperfixations[0].multiplier_x10, Some(32));
        assert_eq!(stats.hyperfixations[1].kind, HyperfixationKind::NewObsession);
        assert_eq!(stats.hyperfixations[1].title, "New Obsession");
        assert_eq!(stats.hyperfixations[1].multiplier_x10, None);

        assert_eq!(stats.loop_streaks.len(), 1);
        assert_eq!(stats.loop_streaks[0].track_id, spike_track.id);
        assert_eq!(stats.loop_streaks[0].streak_count, 3);
        assert_eq!(stats.loop_streaks[0].total_listened_ms, 540_000);
    }

    #[test]
    fn query_source_split_calculates_exact_shares_across_all_sources() {
        let mut store = SqliteStore::open_in_memory().unwrap();
        let now = 8_000_000;

        seed_session(&mut store, "Spotify.exe", "S1", "A", now - 10, 100_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "S2", "A", now - 20, 100_000, PlayOutcome::Played);
        seed_session(&mut store, "Spotify.exe", "S3", "A", now - 30, 100_000, PlayOutcome::Played);
        seed_session(&mut store, "Chrome", "Y1", "B", now - 40, 700_000, PlayOutcome::Played);
        let ign = seed_session(&mut store, "VLC", "Lecture", "Prof", now - 50, 999_000, PlayOutcome::Played);
        store.set_track_ignored(ign.id, true).unwrap();

        let by_plays = store
            .query_source_split(
                &SourceSplitQuery {
                    range: TimeRange::AllTime,
                    rank_by: RankBy::Plays,
                    limit: 20,
                },
                now,
            )
            .unwrap();
        assert_eq!(by_plays.total_plays, 4);
        assert_eq!(by_plays.total_listened_ms, 1_000_000);
        assert_eq!(by_plays.sources.len(), 2);
        assert_eq!(by_plays.sources[0].source_app, "Spotify.exe");
        assert_eq!(by_plays.sources[0].play_share_bps, 7_500);
        assert_eq!(by_plays.sources[0].duration_share_bps, 3_000);
        assert_eq!(by_plays.sources[1].source_app, "Chrome");
        assert_eq!(by_plays.sources[1].play_share_bps, 2_500);
        assert_eq!(by_plays.sources[1].duration_share_bps, 7_000);

        let by_dur = store
            .query_source_split(
                &SourceSplitQuery {
                    range: TimeRange::AllTime,
                    rank_by: RankBy::DurationMs,
                    limit: 1,
                },
                now,
            )
            .unwrap();
        assert_eq!(by_dur.sources.len(), 1);
        assert_eq!(by_dur.sources[0].source_app, "Chrome");
        // Shares remain relative to global totals even when limited.
        assert_eq!(by_dur.sources[0].duration_share_bps, 7_000);
    }
}
