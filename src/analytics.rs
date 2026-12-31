use serde::{Deserialize, Serialize};

use crate::model::PlayOutcome;

/// Supported time windows for on-demand analytics queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeRange {
    Today,
    Last7Days,
    Last30Days,
    AllTime,
    Custom { start_unix: i64, end_unix: i64 },
}

impl TimeRange {
    /// Convert this range into optional `(start_inclusive, end_inclusive)` unix seconds.
    pub fn bounds(&self, now_unix: i64) -> Option<(i64, Option<i64>)> {
        match self {
            Self::Today => Some((now_unix.saturating_sub(86_400), None)),
            Self::Last7Days => Some((now_unix.saturating_sub(7 * 86_400), None)),
            Self::Last30Days => Some((now_unix.saturating_sub(30 * 86_400), None)),
            Self::AllTime => None,
            Self::Custom {
                start_unix,
                end_unix,
            } => Some((*start_unix, Some(*end_unix))),
        }
    }
}

/// Ranking metric used for leaderboards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankBy {
    Plays,
    DurationMs,
}

/// Query parameters for building a leaderboard snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardQuery {
    pub range: TimeRange,
    pub rank_by: RankBy,
    pub limit: usize,
    pub source_app: Option<String>,
}

impl Default for LeaderboardQuery {
    fn default() -> Self {
        Self {
            range: TimeRange::Last7Days,
            rank_by: RankBy::Plays,
            limit: 10,
            source_app: None,
        }
    }
}

/// Generic ranked row for Top Tracks, Top Artists, Top Sources, or Skip lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardRow {
    pub track_id: Option<i64>,
    pub label: String,
    pub secondary: Option<String>,
    pub play_count: u64,
    pub skip_count: u64,
    pub total_listened_ms: u64,
    pub art_hash: Option<String>,
}

/// Recent listening event enriched with effective canonical track metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentPlayRow {
    pub event_id: i64,
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub outcome: PlayOutcome,
    pub listened_ms: u64,
    pub ended_at_unix: i64,
    pub art_hash: Option<String>,
}

/// Combined summary payload returned by the local leaderboard endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalyticsSummary {
    pub total_plays: u64,
    pub total_skips: u64,
    pub total_listened_ms: u64,
    pub unique_tracks: u64,
    pub available_sources: Vec<String>,
    pub top_tracks: Vec<LeaderboardRow>,
    pub top_artists: Vec<LeaderboardRow>,
    pub top_sources: Vec<LeaderboardRow>,
    pub skip_shame: Vec<LeaderboardRow>,
    pub recent_plays: Vec<RecentPlayRow>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_time_range_bounds() {
        let now = 10_000_000;
        assert_eq!(TimeRange::Today.bounds(now), Some((now - 86_400, None)));
        assert_eq!(
            TimeRange::Last7Days.bounds(now),
            Some((now - 7 * 86_400, None))
        );
        assert_eq!(
            TimeRange::Last30Days.bounds(now),
            Some((now - 30 * 86_400, None))
        );
        assert_eq!(TimeRange::AllTime.bounds(now), None);
        assert_eq!(
            TimeRange::Custom {
                start_unix: 100,
                end_unix: 200
            }
            .bounds(now),
            Some((100, Some(200)))
        );
    }
}
