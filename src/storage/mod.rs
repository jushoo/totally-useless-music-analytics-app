pub mod art;
pub mod sqlite;

use std::fmt;

use crate::model::{CanonicalTrack, PlayEvent};
use crate::normalize::NormalizedTrack;

/// Embedded SQLite DDL executed on database initialization.
pub const SCHEMA_SQL: &str = include_str!("schema.sql");

/// Errors returned by local storage backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    NotImplemented,
    NotFound(String),
    InvalidInput(String),
    Database(String),
    Io(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImplemented => write!(f, "storage backend is not implemented yet"),
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Database(msg) => write!(f, "storage error: {msg}"),
            Self::Io(msg) => write!(f, "storage I/O error: {msg}"),
        }
    }
}

impl std::error::Error for StorageError {}

/// Storage abstraction backed by SQLite (`sqlite::SqliteStore`).
pub trait EventStore {
    fn upsert_track(
        &mut self,
        normalized: &NormalizedTrack,
        album: Option<&str>,
        art_hash: Option<&str>,
    ) -> Result<CanonicalTrack, StorageError>;

    fn record_event(&mut self, event: &PlayEvent) -> Result<i64, StorageError>;

    fn list_recent_events(&self, limit: usize) -> Result<Vec<PlayEvent>, StorageError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_contains_expected_tables_and_indexes() {
        for needle in [
            "PRAGMA foreign_keys = ON;",
            "CREATE TABLE IF NOT EXISTS schema_migrations",
            "CREATE TABLE IF NOT EXISTS tracks",
            "CREATE TABLE IF NOT EXISTS play_events",
            "CREATE TABLE IF NOT EXISTS source_rules",
            "idx_tracks_canonical_key",
            "idx_play_events_started_at",
            "idx_play_events_ended_at",
            "idx_play_events_track_started",
            "idx_play_events_source_app",
        ] {
            assert!(
                SCHEMA_SQL.contains(needle),
                "expected schema.sql to contain `{needle}`"
            );
        }
    }
}
