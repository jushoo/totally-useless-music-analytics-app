use serde::{Deserialize, Serialize};

/// Current playback state reported by the operating system media session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
    Unknown,
}

/// Raw snapshot captured from a media source (e.g., Windows SMTC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMediaSnapshot {
    pub source_app: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    pub position_ms: Option<u64>,
    pub status: PlaybackStatus,
    pub art_hash: Option<String>,
}

/// Deduplicated canonical track record stored in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalTrack {
    pub id: i64,
    pub canonical_key: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub art_hash: Option<String>,
    pub is_ignored: bool,
    pub merged_into_track_id: Option<i64>,
}

/// Classification of a finished playback session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayOutcome {
    Played,
    Skipped,
    Partial,
}

impl PlayOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Played => "played",
            Self::Skipped => "skipped",
            Self::Partial => "partial",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "played" => Some(Self::Played),
            "skipped" => Some(Self::Skipped),
            "partial" => Some(Self::Partial),
            _ => None,
        }
    }
}

/// Append-only listening event preserving original raw metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayEvent {
    pub id: i64,
    pub track_id: i64,
    pub source_app: String,
    pub raw_title: String,
    pub raw_artist: String,
    pub raw_album: Option<String>,
    pub started_at_unix: i64,
    pub ended_at_unix: i64,
    pub listened_ms: u64,
    pub track_duration_ms: Option<u64>,
    pub outcome: PlayOutcome,
}

/// Tracking mode for a source application in `source_rules`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRuleMode {
    Track,
    Filter,
    Ignore,
}

impl SourceRuleMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Filter => "filter",
            Self::Ignore => "ignore",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "track" => Some(Self::Track),
            "filter" => Some(Self::Filter),
            "ignore" => Some(Self::Ignore),
            _ => None,
        }
    }
}

/// Per-application filtering rule stored in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRule {
    pub source_app: String,
    pub mode: SourceRuleMode,
    pub max_duration_secs: Option<u64>,
    pub min_duration_secs: Option<u64>,
}

/// Relationship row describing a manually merged track and its resolved target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergedTrackRow {
    pub source_id: i64,
    pub source_title: String,
    pub source_artist: String,
    pub target_id: i64,
    pub target_title: String,
    pub target_artist: String,
}

/// Full point-in-time snapshot of local listening data for JSON/CSV exports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportSnapshot {
    pub exported_at_unix: i64,
    pub schema_version: u32,
    pub tracks: Vec<CanonicalTrack>,
    pub play_events: Vec<PlayEvent>,
    pub source_rules: Vec<SourceRule>,
}
