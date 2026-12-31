/// Supported time windows for on-demand analytics queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeRange {
    Today,
    Last7Days,
    Last30Days,
    AllTime,
    Custom { start_unix: i64, end_unix: i64 },
}

/// Ranking metric used for leaderboards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankBy {
    Plays,
    DurationMs,
}

/// Query parameters for building a leaderboard snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaderboardRow {
    pub label: String,
    pub secondary: Option<String>,
    pub play_count: u64,
    pub skip_count: u64,
    pub total_listened_ms: u64,
    pub art_hash: Option<String>,
}

/// Combined summary payload returned by the local leaderboard endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsSummary {
    pub total_plays: u64,
    pub total_skips: u64,
    pub total_listened_ms: u64,
    pub top_tracks: Vec<LeaderboardRow>,
    pub top_artists: Vec<LeaderboardRow>,
    pub top_sources: Vec<LeaderboardRow>,
    pub skip_shame: Vec<LeaderboardRow>,
}
