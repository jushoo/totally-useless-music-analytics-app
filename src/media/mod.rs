pub mod smtc;

use std::fmt;

use crate::model::{PlayOutcome, RawMediaSnapshot};

/// Errors produced by a platform media session watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaError {
    Unavailable(String),
    Io(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "media source unavailable: {msg}"),
            Self::Io(msg) => write!(f, "media watcher I/O error: {msg}"),
        }
    }
}

impl std::error::Error for MediaError {}

/// Platform abstraction for observing the active media playback session.
///
/// Windows uses SMTC (`smtc::SmtcWatcher`); future backends can implement MPRIS
/// on Linux or MediaRemote/NowPlaying on macOS behind the same trait.
pub trait MediaWatcher {
    fn name(&self) -> &'static str;
    fn snapshot(&self) -> Result<Option<RawMediaSnapshot>, MediaError>;
}

/// Classify a finished playback session as `Played`, `Skipped`, or `Partial`.
///
/// A session counts as `Played` if active listening time meets either:
/// - `>= min_play_secs`, or
/// - `>= min_play_ratio` of `track_duration_ms` (when duration is known and > 0).
pub fn classify_outcome(
    listened_ms: u64,
    track_duration_ms: Option<u64>,
    min_play_secs: u64,
    min_play_ratio: f32,
    skip_threshold_secs: u64,
) -> PlayOutcome {
    let min_play_ms = min_play_secs.saturating_mul(1000);
    let skip_ms = skip_threshold_secs.saturating_mul(1000);

    let meets_ratio = track_duration_ms
        .filter(|&d| d > 0)
        .is_some_and(|d| (listened_ms as f64) >= (d as f64) * (min_play_ratio.clamp(0.0, 1.0) as f64));

    if listened_ms >= min_play_ms || meets_ratio {
        PlayOutcome::Played
    } else if listened_ms < skip_ms {
        PlayOutcome::Skipped
    } else {
        PlayOutcome::Partial
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_standard_play_after_30_seconds() {
        assert_eq!(
            classify_outcome(30_000, Some(210_000), 30, 0.5, 15),
            PlayOutcome::Played
        );
    }

    #[test]
    fn classifies_short_track_by_ratio() {
        assert_eq!(
            classify_outcome(20_000, Some(40_000), 30, 0.5, 15),
            PlayOutcome::Played
        );
    }

    #[test]
    fn classifies_skip_under_threshold() {
        assert_eq!(
            classify_outcome(8_000, Some(180_000), 30, 0.5, 15),
            PlayOutcome::Skipped
        );
    }

    #[test]
    fn classifies_partial_between_skip_and_play_thresholds() {
        assert_eq!(
            classify_outcome(22_000, Some(180_000), 30, 0.5, 15),
            PlayOutcome::Partial
        );
    }

    #[test]
    fn handles_missing_or_zero_duration() {
        assert_eq!(classify_outcome(35_000, None, 30, 0.5, 15), PlayOutcome::Played);
        assert_eq!(classify_outcome(20_000, None, 30, 0.5, 15), PlayOutcome::Partial);
        assert_eq!(classify_outcome(5_000, Some(0), 30, 0.5, 15), PlayOutcome::Skipped);
    }
}
