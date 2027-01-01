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

/// Query parameters for the daily listening heatmap and 24-hour clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapQuery {
    pub days: u32,
    pub range: TimeRange,
    pub source_app: Option<String>,
    pub tz_offset_mins: Option<i32>,
}

impl Default for HeatmapQuery {
    fn default() -> Self {
        Self {
            days: 365,
            range: TimeRange::Last7Days,
            source_app: None,
            tz_offset_mins: None,
        }
    }
}

/// Sparse daily listening activity bucket in local calendar time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyActivityBucket {
    pub date: String,
    pub play_count: u64,
    pub skip_count: u64,
    pub listened_ms: u64,
    pub intensity: u8,
}

/// Listening activity bucket for a single local hour of the day (`0..=23`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HourlyBucket {
    pub hour: u8,
    pub play_count: u64,
    pub skip_count: u64,
    pub listened_ms: u64,
}

/// Combined payload for the daily heatmap and 24-hour clock endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapStats {
    pub days_window: u32,
    pub today_date: String,
    pub active_days: u32,
    pub current_streak_days: u32,
    pub longest_streak_days: u32,
    pub peak_hour: Option<u8>,
    pub chronotype_label: String,
    pub daily: Vec<DailyActivityBucket>,
    pub hourly: Vec<HourlyBucket>,
}

/// Query parameters for skip analytics and zero-skip certified bangers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipStatsQuery {
    pub range: TimeRange,
    pub rank_by: RankBy,
    pub source_app: Option<String>,
    pub limit: usize,
    pub min_banger_plays: u64,
}

impl Default for SkipStatsQuery {
    fn default() -> Self {
        Self {
            range: TimeRange::Last7Days,
            rank_by: RankBy::Plays,
            source_app: None,
            limit: 10,
            min_banger_plays: 3,
        }
    }
}

/// Per-track skip statistics for the Skip Hall of Shame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipTrackRow {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub art_hash: Option<String>,
    pub play_count: u64,
    pub skip_count: u64,
    pub partial_count: u64,
    pub total_listened_ms: u64,
    pub avg_skip_ms: u64,
    pub skip_rate_bps: u16,
}

/// Track with zero skips and at least `min_banger_plays` completed plays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BangerTrackRow {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub art_hash: Option<String>,
    pub play_count: u64,
    pub total_listened_ms: u64,
}

/// Payload for `/api/stats/skips`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkipStats {
    pub total_plays: u64,
    pub total_skips: u64,
    pub total_partials: u64,
    pub overall_skip_rate_bps: u16,
    pub avg_skip_ms: u64,
    pub min_banger_plays: u64,
    pub hall_of_shame: Vec<SkipTrackRow>,
    pub certified_bangers: Vec<BangerTrackRow>,
}

/// Query parameters for the hyperfixation and repeat-loop detector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopStatsQuery {
    pub range: TimeRange,
    pub source_app: Option<String>,
    pub limit: usize,
    pub min_recent_plays: u64,
    pub min_streak: u64,
}

impl Default for LoopStatsQuery {
    fn default() -> Self {
        Self {
            range: TimeRange::Last7Days,
            source_app: None,
            limit: 8,
            min_recent_plays: 4,
            min_streak: 3,
        }
    }
}

/// Classification of a detected weekly hyperfixation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HyperfixationKind {
    Spike,
    NewObsession,
}

/// Track spiking above its 4-week baseline or newly dominating the past 7 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HyperfixationRow {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub art_hash: Option<String>,
    pub kind: HyperfixationKind,
    pub recent_plays: u64,
    pub baseline_plays: u64,
    pub recent_listened_ms: u64,
    pub multiplier_x10: Option<u32>,
}

/// Consecutive back-to-back playback streak of the same canonical track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopStreakRow {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub art_hash: Option<String>,
    pub streak_count: u64,
    pub total_listened_ms: u64,
    pub started_at_unix: i64,
    pub ended_at_unix: i64,
}

/// Payload for `/api/stats/loops`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopStats {
    pub baseline_days_available: u32,
    pub hyperfixations: Vec<HyperfixationRow>,
    pub loop_streaks: Vec<LoopStreakRow>,
}

/// Query parameters for the source split breakdown endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSplitQuery {
    pub range: TimeRange,
    pub rank_by: RankBy,
    pub limit: usize,
}

impl Default for SourceSplitQuery {
    fn default() -> Self {
        Self {
            range: TimeRange::Last7Days,
            rank_by: RankBy::Plays,
            limit: 20,
        }
    }
}

/// Per-application listening ratio row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceShareRow {
    pub source_app: String,
    pub play_count: u64,
    pub skip_count: u64,
    pub total_listened_ms: u64,
    pub play_share_bps: u16,
    pub duration_share_bps: u16,
}

/// Payload for `/api/stats/sources`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSplitStats {
    pub total_plays: u64,
    pub total_listened_ms: u64,
    pub sources: Vec<SourceShareRow>,
}

/// Convert `part / total` into rounded half-up basis points (`0..=10_000`) safely using `u128`.
pub fn basis_points(part: u64, total: u64) -> u16 {
    if total == 0 {
        return 0;
    }
    let num = (part as u128) * 10_000 + (total as u128) / 2;
    (num / (total as u128)).min(10_000) as u16
}

/// Strictly parse `"YYYY-MM-DD"` into days since the Unix epoch using Howard Hinnant's `days_from_civil`.
pub fn parse_ymd_to_epoch_day(ymd: &str) -> Option<i64> {
    let bytes = ymd.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    if !bytes[0..4].iter().all(u8::is_ascii_digit)
        || !bytes[5..7].iter().all(u8::is_ascii_digit)
        || !bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let y: i64 = ymd[0..4].parse().ok()?;
    let m: u32 = ymd[5..7].parse().ok()?;
    let d: u32 = ymd[8..10].parse().ok()?;
    if !(1..=12).contains(&m) || d < 1 {
        return None;
    }
    let is_leap = (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0);
    let max_day = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap => 29,
        2 => 28,
        _ => return None,
    };
    if d > max_day {
        return None;
    }

    let y_adj = y - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400; // [0, 399]
    let m_i64 = i64::from(m);
    let mp = if m_i64 > 2 { m_i64 - 3 } else { m_i64 + 9 }; // [0, 11]
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    Some(era * 146_097 + doe - 719_468)
}

/// Compute `(current_streak_days, longest_streak_days)` from sorted ascending epoch days.
///
/// The current streak counts consecutive active days ending on `today_day` or `today_day - 1`,
/// so a multi-day streak stays intact right after midnight before today's first play.
pub fn compute_streaks(active_days_asc: &[i64], today_day: i64) -> (u32, u32) {
    let mut longest: u32 = 0;
    let mut run: u32 = 0;
    let mut prev: Option<i64> = None;

    for &day in active_days_asc {
        match prev {
            Some(p) if day == p => continue,
            Some(p) if day == p.saturating_add(1) => {
                run = run.saturating_add(1);
            }
            _ => {
                run = 1;
            }
        }
        prev = Some(day);
        if run > longest {
            longest = run;
        }
    }

    let current = match prev {
        Some(last) if last == today_day || last == today_day.saturating_sub(1) => run,
        _ => 0,
    };

    (current, longest)
}

/// Assign heatmap intensity levels (`0..=4`) using quartiles across non-zero activity scores.
///
/// Scores by `listened_ms` when any bucket has positive listening time, falling back to `play_count`.
pub fn assign_heatmap_intensities(buckets: &mut [DailyActivityBucket]) {
    let use_ms = buckets.iter().any(|b| b.listened_ms > 0);
    let score_of = |b: &DailyActivityBucket| -> u64 {
        if use_ms { b.listened_ms } else { b.play_count }
    };

    let mut active_scores: Vec<u64> = buckets
        .iter()
        .map(score_of)
        .filter(|&s| s > 0)
        .collect();
    if active_scores.is_empty() {
        for b in buckets {
            b.intensity = 0;
        }
        return;
    }

    active_scores.sort_unstable();
    let min_val = active_scores[0];
    let max_val = active_scores[active_scores.len() - 1];
    if min_val == max_val {
        for b in buckets {
            b.intensity = if score_of(b) > 0 { 4 } else { 0 };
        }
        return;
    }

    let n = active_scores.len();
    let q1 = active_scores[n / 4];
    let q2 = active_scores[n / 2];
    let q3 = active_scores[(n * 3) / 4];

    for b in buckets {
        let s = score_of(b);
        b.intensity = if s == 0 {
            0
        } else if s == max_val {
            4
        } else if s <= q1 {
            1
        } else if s <= q2 {
            2
        } else if s <= q3 {
            3
        } else {
            4
        };
    }
}

/// Map a peak local listening hour (`0..=23`) to a concise chronotype label.
pub fn chronotype_for_hour(peak_hour: Option<u8>) -> &'static str {
    match peak_hour {
        None => "Silent",
        Some(0..=4) => "Late-Night Owl",
        Some(5..=9) => "Early Bird",
        Some(10..=16) => "Daytime Listener",
        Some(17..=23) => "Evening Unwinder",
        Some(_) => "Silent",
    }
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

    #[test]
    fn computes_basis_points_with_rounding_and_overflow_safety() {
        assert_eq!(basis_points(0, 0), 0);
        assert_eq!(basis_points(5, 0), 0);
        assert_eq!(basis_points(1, 2), 5_000);
        assert_eq!(basis_points(2, 3), 6_667);
        assert_eq!(basis_points(1, 3), 3_333);
        assert_eq!(basis_points(10, 5), 10_000);
        assert_eq!(basis_points(u64::MAX, u64::MAX), 10_000);
        assert_eq!(basis_points(u64::MAX / 2, u64::MAX), 5_000);
    }

    #[test]
    fn parses_ymd_to_epoch_day_strictly() {
        assert_eq!(parse_ymd_to_epoch_day("1970-01-01"), Some(0));
        assert_eq!(parse_ymd_to_epoch_day("1969-12-31"), Some(-1));
        assert_eq!(parse_ymd_to_epoch_day("2024-02-29"), Some(19_782));
        assert_eq!(parse_ymd_to_epoch_day("2024-03-01"), Some(19_783));
        assert_eq!(parse_ymd_to_epoch_day("2026-01-01"), Some(20_454));

        // Invalid formats and impossible calendar dates.
        assert_eq!(parse_ymd_to_epoch_day("2023-02-29"), None);
        assert_eq!(parse_ymd_to_epoch_day("2026-13-01"), None);
        assert_eq!(parse_ymd_to_epoch_day("2026-00-10"), None);
        assert_eq!(parse_ymd_to_epoch_day("2026-04-31"), None);
        assert_eq!(parse_ymd_to_epoch_day("2026/01/01"), None);
        assert_eq!(parse_ymd_to_epoch_day("26-01-01"), None);
        assert_eq!(parse_ymd_to_epoch_day("not-a-date"), None);
    }

    #[test]
    fn computes_current_and_longest_streaks() {
        assert_eq!(compute_streaks(&[], 100), (0, 0));
        assert_eq!(compute_streaks(&[100], 100), (1, 1));
        // Streak stays alive when yesterday was active but today has no plays yet.
        assert_eq!(compute_streaks(&[97, 98, 99], 100), (3, 3));
        // Gap ending two days ago breaks current streak while preserving longest.
        assert_eq!(compute_streaks(&[90, 91, 92, 93, 97, 98], 100), (0, 4));
        // Duplicate days are collapsed cleanly.
        assert_eq!(compute_streaks(&[98, 98, 99, 99, 100], 100), (3, 3));
        // Multi-month continuity ending today.
        assert_eq!(compute_streaks(&[10, 11, 99, 100], 100), (2, 2));
    }

    #[test]
    fn assigns_heatmap_intensities_across_quartiles_and_edge_cases() {
        let mut empty = vec![DailyActivityBucket {
            date: "2026-01-01".to_string(),
            play_count: 0,
            skip_count: 0,
            listened_ms: 0,
            intensity: 9,
        }];
        assign_heatmap_intensities(&mut empty);
        assert_eq!(empty[0].intensity, 0);

        let mut single = vec![DailyActivityBucket {
            date: "2026-01-01".to_string(),
            play_count: 2,
            skip_count: 0,
            listened_ms: 120_000,
            intensity: 0,
        }];
        assign_heatmap_intensities(&mut single);
        assert_eq!(single[0].intensity, 4);

        let mut spread: Vec<DailyActivityBucket> = [0, 100, 200, 300, 400, 500, 600, 700, 800]
            .into_iter()
            .enumerate()
            .map(|(i, ms)| DailyActivityBucket {
                date: format!("2026-01-{:02}", i + 1),
                play_count: u64::from(ms > 0),
                skip_count: 0,
                listened_ms: ms,
                intensity: 0,
            })
            .collect();
        assign_heatmap_intensities(&mut spread);
        assert_eq!(spread[0].intensity, 0);
        assert_eq!(spread[1].intensity, 1);
        assert_eq!(spread[8].intensity, 4);
        assert!(spread.windows(2).all(|w| w[0].intensity <= w[1].intensity));

        // Falls back to play_count when all listened_ms are zero.
        let mut zero_ms = vec![
            DailyActivityBucket {
                date: "2026-01-01".to_string(),
                play_count: 1,
                skip_count: 0,
                listened_ms: 0,
                intensity: 0,
            },
            DailyActivityBucket {
                date: "2026-01-02".to_string(),
                play_count: 10,
                skip_count: 0,
                listened_ms: 0,
                intensity: 0,
            },
        ];
        assign_heatmap_intensities(&mut zero_ms);
        assert_eq!(zero_ms[0].intensity, 1);
        assert_eq!(zero_ms[1].intensity, 4);
    }

    #[test]
    fn maps_chronotypes_for_all_hours() {
        assert_eq!(chronotype_for_hour(None), "Silent");
        assert_eq!(chronotype_for_hour(Some(0)), "Late-Night Owl");
        assert_eq!(chronotype_for_hour(Some(4)), "Late-Night Owl");
        assert_eq!(chronotype_for_hour(Some(5)), "Early Bird");
        assert_eq!(chronotype_for_hour(Some(9)), "Early Bird");
        assert_eq!(chronotype_for_hour(Some(10)), "Daytime Listener");
        assert_eq!(chronotype_for_hour(Some(16)), "Daytime Listener");
        assert_eq!(chronotype_for_hour(Some(17)), "Evening Unwinder");
        assert_eq!(chronotype_for_hour(Some(23)), "Evening Unwinder");
        assert_eq!(chronotype_for_hour(Some(24)), "Silent");
    }
}
