use std::time::Instant;

use crate::config::AppConfig;
use crate::media::classify_outcome;
use crate::model::{PlayOutcome, PlaybackStatus, RawMediaSnapshot, SourceRule, SourceRuleMode};

/// Maximum elapsed duration credited for a single interval between ticks/snapshots.
/// Guards against OS sleep/hibernate crediting hours to one song.
const MAX_TICK_DELTA_MS: u64 = 60_000;

/// Minimum track length (ms) required before repeat-one loop detection activates.
const MIN_LOOP_TRACK_DURATION_MS: u64 = 15_000;

/// Minimum accumulated play time (ms) before treating a jump back to start as a new looped play.
const MIN_LOOP_PLAYED_MS: u64 = 10_000;

/// In-flight playback session owned by [`SessionTracker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSession {
    pub source_app: String,
    pub raw_title: String,
    pub raw_artist: String,
    pub raw_album: Option<String>,
    pub duration_ms: Option<u64>,
    pub art_hash: Option<String>,
    pub started_at_unix: i64,
    pub accumulated_play_ms: u64,
    pub last_playing_instant: Option<Instant>,
    pub last_position_ms: Option<u64>,
    pub status: PlaybackStatus,
}

impl ActiveSession {
    /// Active listening time accumulated so far, including the running segment if playing.
    pub fn elapsed_ms(&self, now: Instant) -> u64 {
        let live = self
            .last_playing_instant
            .map(|start| cap_delta_ms(now, start))
            .unwrap_or(0);
        self.accumulated_play_ms.saturating_add(live)
    }

    fn matches_snapshot(&self, snapshot: &RawMediaSnapshot) -> bool {
        eq_trimmed_ignore_case(&self.source_app, &snapshot.source_app)
            && eq_trimmed_ignore_case(&self.raw_title, &snapshot.title)
            && eq_trimmed_ignore_case(&self.raw_artist, &snapshot.artist)
    }
}

/// Finalized playback session ready to normalize and persist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedSession {
    pub source_app: String,
    pub raw_title: String,
    pub raw_artist: String,
    pub raw_album: Option<String>,
    pub art_hash: Option<String>,
    pub started_at_unix: i64,
    pub ended_at_unix: i64,
    pub listened_ms: u64,
    pub track_duration_ms: Option<u64>,
    pub outcome: PlayOutcome,
}

/// Stateful active-time playback session tracker.
///
/// Tracks real listening time (pauses stop the clock), detects repeat-one loops,
/// filters Spotify ads and overly long browser videos, and classifies each finished
/// session via [`crate::media::classify_outcome`].
#[derive(Debug, Clone)]
pub struct SessionTracker {
    config: AppConfig,
    active: Option<ActiveSession>,
    tracking_paused: bool,
}

impl SessionTracker {
    pub fn new(config: AppConfig) -> Self {
        Self {
            config,
            active: None,
            tracking_paused: false,
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn active_session(&self) -> Option<&ActiveSession> {
        self.active.as_ref()
    }

    pub fn is_tracking_paused(&self) -> bool {
        self.tracking_paused
    }

    /// Pause or resume tracking. Pausing flushes any active session immediately.
    pub fn set_tracking_paused(
        &mut self,
        paused: bool,
        now: Instant,
        unix_now: i64,
    ) -> Option<CompletedSession> {
        if self.tracking_paused == paused {
            return None;
        }
        self.tracking_paused = paused;
        if paused {
            self.flush(now, unix_now)
        } else {
            None
        }
    }

    /// Process a media snapshot at `(now, unix_now)` and return a completed session if one ended.
    pub fn on_snapshot(
        &mut self,
        snapshot: Option<RawMediaSnapshot>,
        now: Instant,
        unix_now: i64,
    ) -> Option<CompletedSession> {
        self.on_snapshot_with_rule(snapshot, None, now, unix_now)
    }

    /// Process a media snapshot alongside an optional matching [`SourceRule`].
    ///
    /// Explicit `Track` or `Filter` rules override the default hardcoded browser duration cap.
    pub fn on_snapshot_with_rule(
        &mut self,
        snapshot: Option<RawMediaSnapshot>,
        rule: Option<&SourceRule>,
        now: Instant,
        unix_now: i64,
    ) -> Option<CompletedSession> {
        if self.tracking_paused {
            return None;
        }

        let Some(snap) = snapshot else {
            return self.flush(now, unix_now);
        };

        if !snapshot_allowed_by_rule(&snap, rule) {
            return self.flush(now, unix_now);
        }

        let explicit_rule = matches!(
            rule.map(|r| r.mode),
            Some(SourceRuleMode::Track | SourceRuleMode::Filter)
        );
        if snap.title.trim().is_empty()
            || is_ad_snapshot(&snap)
            || (!explicit_rule && self.exceeds_browser_cap(&snap))
        {
            return self.flush(now, unix_now);
        }

        match snap.status {
            PlaybackStatus::Playing => self.handle_playing(snap, now, unix_now),
            PlaybackStatus::Paused => self.handle_paused(snap, now, unix_now),
            PlaybackStatus::Stopped | PlaybackStatus::Unknown => self.flush(now, unix_now),
        }
    }

    /// Flush and finalize the current active session, if any.
    pub fn flush(&mut self, now: Instant, unix_now: i64) -> Option<CompletedSession> {
        let mut session = self.active.take()?;
        if let Some(started) = session.last_playing_instant.take() {
            session.accumulated_play_ms = session
                .accumulated_play_ms
                .saturating_add(cap_delta_ms(now, started));
        }

        let listened_ms = session.accumulated_play_ms;
        if listened_ms < self.config.min_event_ms {
            return None;
        }

        let outcome = classify_outcome(
            listened_ms,
            session.duration_ms,
            self.config.min_play_secs,
            self.config.min_play_ratio,
            self.config.skip_threshold_secs,
        );

        Some(CompletedSession {
            source_app: session.source_app,
            raw_title: session.raw_title,
            raw_artist: session.raw_artist,
            raw_album: session.raw_album,
            art_hash: session.art_hash,
            started_at_unix: session.started_at_unix,
            ended_at_unix: unix_now.max(session.started_at_unix),
            listened_ms,
            track_duration_ms: session.duration_ms,
            outcome,
        })
    }

    fn handle_playing(
        &mut self,
        snap: RawMediaSnapshot,
        now: Instant,
        unix_now: i64,
    ) -> Option<CompletedSession> {
        let is_same = self
            .active
            .as_ref()
            .is_some_and(|cur| cur.matches_snapshot(&snap));

        if !is_same {
            let completed = self.flush(now, unix_now);
            self.active = Some(start_active_session(snap, now, unix_now));
            return completed;
        }

        let should_loop = if let Some(cur) = self.active.as_mut() {
            if let Some(started) = cur.last_playing_instant.take() {
                cur.accumulated_play_ms = cur
                    .accumulated_play_ms
                    .saturating_add(cap_delta_ms(now, started));
            }
            let effective_dur = snap.duration_ms.or(cur.duration_ms);
            let looped = is_repeat_loop(
                effective_dur,
                cur.last_position_ms,
                snap.position_ms,
                cur.accumulated_play_ms,
            );
            if !looped {
                cur.last_playing_instant = Some(now);
                cur.status = PlaybackStatus::Playing;
                cur.last_position_ms = snap.position_ms.or(cur.last_position_ms);
                if cur.duration_ms.is_none() {
                    cur.duration_ms = snap.duration_ms;
                }
                if cur.art_hash.is_none() {
                    cur.art_hash = snap.art_hash.clone();
                }
                if cur.raw_album.is_none() {
                    cur.raw_album = snap.album.clone();
                }
            }
            looped
        } else {
            false
        };

        if should_loop {
            let completed = self.flush(now, unix_now);
            self.active = Some(start_active_session(snap, now, unix_now));
            return completed;
        }

        None
    }

    fn handle_paused(
        &mut self,
        snap: RawMediaSnapshot,
        now: Instant,
        unix_now: i64,
    ) -> Option<CompletedSession> {
        let is_same = self
            .active
            .as_ref()
            .is_some_and(|cur| cur.matches_snapshot(&snap));

        if !is_same {
            return self.flush(now, unix_now);
        }

        if let Some(cur) = self.active.as_mut() {
            if let Some(started) = cur.last_playing_instant.take() {
                cur.accumulated_play_ms = cur
                    .accumulated_play_ms
                    .saturating_add(cap_delta_ms(now, started));
            }
            cur.status = PlaybackStatus::Paused;
            cur.last_position_ms = snap.position_ms.or(cur.last_position_ms);
            if cur.duration_ms.is_none() {
                cur.duration_ms = snap.duration_ms;
            }
            if cur.art_hash.is_none() {
                cur.art_hash = snap.art_hash;
            }
            if cur.raw_album.is_none() {
                cur.raw_album = snap.album;
            }
        }
        None
    }

    fn exceeds_browser_cap(&self, snap: &RawMediaSnapshot) -> bool {
        let Some(max_secs) = self.config.browser_max_duration_secs else {
            return false;
        };
        if !is_browser_source(&snap.source_app) {
            return false;
        }
        snap.duration_ms
            .is_some_and(|dur| dur > max_secs.saturating_mul(1000))
    }
}

/// Returns true if `snapshot` should be skipped based on a stored [`SourceRule`].
pub fn snapshot_allowed_by_rule(snapshot: &RawMediaSnapshot, rule: Option<&SourceRule>) -> bool {
    let Some(rule) = rule else {
        return true;
    };

    match rule.mode {
        SourceRuleMode::Ignore => false,
        SourceRuleMode::Track => true,
        SourceRuleMode::Filter => {
            if let Some(dur_ms) = snapshot.duration_ms {
                if let Some(max_s) = rule.max_duration_secs
                    && dur_ms > max_s.saturating_mul(1000)
                {
                    return false;
                }
                if let Some(min_s) = rule.min_duration_secs
                    && dur_ms < min_s.saturating_mul(1000)
                {
                    return false;
                }
            }
            true
        }
    }
}

/// True for Windows AppUserModelIDs corresponding to common web browsers.
pub fn is_browser_source(source_app: &str) -> bool {
    let lower = source_app.to_ascii_lowercase();
    [
        "chrome",
        "msedge",
        "edge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "arc",
        "waterfox",
        "librewolf",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// True for Windows AppUserModelIDs corresponding to dedicated music/media players.
pub fn is_music_app(source_app: &str) -> bool {
    let lower = source_app.to_ascii_lowercase();
    [
        "spotify",
        "applemusic",
        "itunes",
        "tidal",
        "foobar",
        "musicbee",
        "vlc",
        "aimp",
        "winamp",
        "deezer",
        "qobuz",
        "ytmusic",
        "zune",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// True for known ad playback snapshots (currently Spotify audio ads).
pub fn is_ad_snapshot(snapshot: &RawMediaSnapshot) -> bool {
    if !snapshot.source_app.to_ascii_lowercase().contains("spotify") {
        return false;
    }
    let title = snapshot.title.trim();
    let artist = snapshot.artist.trim();
    title.eq_ignore_ascii_case("advertisement")
        || (title.eq_ignore_ascii_case("spotify") && artist.is_empty())
}

fn start_active_session(snap: RawMediaSnapshot, now: Instant, unix_now: i64) -> ActiveSession {
    ActiveSession {
        source_app: snap.source_app,
        raw_title: snap.title,
        raw_artist: snap.artist,
        raw_album: snap.album,
        duration_ms: snap.duration_ms,
        art_hash: snap.art_hash,
        started_at_unix: unix_now,
        accumulated_play_ms: 0,
        last_playing_instant: Some(now),
        last_position_ms: snap.position_ms,
        status: PlaybackStatus::Playing,
    }
}

fn is_repeat_loop(
    duration_ms: Option<u64>,
    last_position_ms: Option<u64>,
    new_position_ms: Option<u64>,
    accumulated_play_ms: u64,
) -> bool {
    let (Some(dur), Some(last_pos), Some(new_pos)) = (duration_ms, last_position_ms, new_position_ms)
    else {
        return false;
    };
    if dur < MIN_LOOP_TRACK_DURATION_MS || accumulated_play_ms < MIN_LOOP_PLAYED_MS {
        return false;
    }
    let near_end = (last_pos as f64) >= (dur as f64) * 0.8 || dur.saturating_sub(last_pos) <= 5_000;
    near_end && new_pos <= 5_000
}

fn cap_delta_ms(now: Instant, start: Instant) -> u64 {
    let raw = now.saturating_duration_since(start).as_millis() as u64;
    raw.min(MAX_TICK_DELTA_MS)
}

fn eq_trimmed_ignore_case(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn snap(
        app: &str,
        title: &str,
        artist: &str,
        status: PlaybackStatus,
        duration_ms: Option<u64>,
        position_ms: Option<u64>,
    ) -> RawMediaSnapshot {
        RawMediaSnapshot {
            source_app: app.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: None,
            duration_ms,
            position_ms,
            status,
            art_hash: None,
        }
    }

    #[test]
    fn tracks_normal_play_and_flushes_on_stop() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        assert!(tracker.on_snapshot(
            Some(snap("Spotify.exe", "Nights", "Frank Ocean", PlaybackStatus::Playing, Some(307_000), Some(0))),
            t0,
            1_000
        ).is_none());

        let done = tracker
            .on_snapshot(
                Some(snap("Spotify.exe", "Nights", "Frank Ocean", PlaybackStatus::Stopped, Some(307_000), Some(45_000))),
                t0 + Duration::from_secs(45),
                1_045,
            )
            .expect("completed session expected");

        assert_eq!(done.listened_ms, 45_000);
        assert_eq!(done.outcome, PlayOutcome::Played);
        assert_eq!(done.started_at_unix, 1_000);
        assert_eq!(done.ended_at_unix, 1_045);
    }

    #[test]
    fn excludes_paused_time_from_active_listening() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Everlong", "Foo Fighters", PlaybackStatus::Playing, Some(250_000), Some(0))),
            t0,
            100,
        );
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Everlong", "Foo Fighters", PlaybackStatus::Paused, Some(250_000), Some(20_000))),
            t0 + Duration::from_secs(20),
            120,
        );
        // Sit paused for 10 minutes.
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Everlong", "Foo Fighters", PlaybackStatus::Playing, Some(250_000), Some(20_000))),
            t0 + Duration::from_secs(620),
            720,
        );
        let done = tracker
            .flush(t0 + Duration::from_secs(635), 735)
            .expect("completed session expected");

        assert_eq!(done.listened_ms, 35_000);
        assert_eq!(done.outcome, PlayOutcome::Played);
    }

    #[test]
    fn classifies_skip_partial_and_drops_blips() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        // Blip (<1s) dropped.
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Blip", "Artist", PlaybackStatus::Playing, Some(180_000), Some(0))),
            t0,
            10,
        );
        assert!(tracker.flush(t0 + Duration::from_millis(500), 10).is_none());

        // Skip (<15s).
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Skip Me", "Artist", PlaybackStatus::Playing, Some(180_000), Some(0))),
            t0 + Duration::from_secs(1),
            11,
        );
        let skip = tracker.flush(t0 + Duration::from_secs(9), 19).unwrap();
        assert_eq!(skip.outcome, PlayOutcome::Skipped);
        assert_eq!(skip.listened_ms, 8_000);

        // Partial (15s..30s).
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Partial", "Artist", PlaybackStatus::Playing, Some(180_000), Some(0))),
            t0 + Duration::from_secs(10),
            20,
        );
        let partial = tracker.flush(t0 + Duration::from_secs(32), 42).unwrap();
        assert_eq!(partial.outcome, PlayOutcome::Partial);
        assert_eq!(partial.listened_ms, 22_000);
    }

    #[test]
    fn detects_short_track_by_ratio() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Interlude", "Artist", PlaybackStatus::Playing, Some(30_000), Some(0))),
            t0,
            10,
        );
        let done = tracker.flush(t0 + Duration::from_secs(16), 26).unwrap();
        assert_eq!(done.outcome, PlayOutcome::Played);
    }

    #[test]
    fn detects_repeat_one_loop_as_separate_play() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Loop", "Artist", PlaybackStatus::Playing, Some(60_000), Some(0))),
            t0,
            100,
        );
        assert!(tracker.on_snapshot(
            Some(snap("Spotify.exe", "Loop", "Artist", PlaybackStatus::Playing, Some(60_000), Some(56_000))),
            t0 + Duration::from_secs(56),
            156,
        ).is_none());

        let first_play = tracker
            .on_snapshot(
                Some(snap("Spotify.exe", "Loop", "Artist", PlaybackStatus::Playing, Some(60_000), Some(1_000))),
                t0 + Duration::from_secs(60),
                160,
            )
            .expect("loop should flush previous play");

        assert_eq!(first_play.outcome, PlayOutcome::Played);
        assert_eq!(first_play.listened_ms, 60_000);

        let second_play = tracker.flush(t0 + Duration::from_secs(95), 195).unwrap();
        assert_eq!(second_play.outcome, PlayOutcome::Played);
        assert_eq!(second_play.listened_ms, 35_000);
    }

    #[test]
    fn filters_spotify_ads_and_long_browser_videos() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Real Song", "Artist", PlaybackStatus::Playing, Some(200_000), Some(0))),
            t0,
            100,
        );
        let flushed = tracker
            .on_snapshot(
                Some(snap("Spotify.exe", "Advertisement", "Spotify", PlaybackStatus::Playing, Some(30_000), Some(0))),
                t0 + Duration::from_secs(40),
                140,
            )
            .expect("ad should flush previous track");
        assert_eq!(flushed.raw_title, "Real Song");
        assert!(tracker.active_session().is_none());

        // Long YouTube video essay (> 900s default cap) is ignored.
        assert!(tracker.on_snapshot(
            Some(snap("Chrome", "3 Hour Video Essay", "Channel", PlaybackStatus::Playing, Some(10_800_000), Some(0))),
            t0 + Duration::from_secs(41),
            141,
        ).is_none());
        assert!(tracker.active_session().is_none());
    }

    #[test]
    fn caps_sleep_jump_delta_and_respects_pause_tracking() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();

        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Night Song", "Artist", PlaybackStatus::Playing, Some(240_000), Some(0))),
            t0,
            100,
        );
        // Simulate laptop waking up 8 hours later with no intermediate events.
        let done = tracker
            .set_tracking_paused(true, t0 + Duration::from_secs(8 * 3600), 100 + 8 * 3600)
            .expect("pausing tracking should flush active session");
        assert_eq!(done.listened_ms, MAX_TICK_DELTA_MS);

        // Snapshots while paused are ignored.
        assert!(tracker.on_snapshot(
            Some(snap("Spotify.exe", "Ignored", "Artist", PlaybackStatus::Playing, Some(180_000), Some(0))),
            t0 + Duration::from_secs(8 * 3600 + 5),
            105 + 8 * 3600,
        ).is_none());
        assert!(tracker.active_session().is_none());
    }

    #[test]
    fn enforces_source_rules() {
        let short_video = snap("Chrome", "Song", "Artist", PlaybackStatus::Playing, Some(180_000), Some(0));
        let long_video = snap("Chrome", "Essay", "Channel", PlaybackStatus::Playing, Some(1_200_000), Some(0));

        let ignore_rule = SourceRule {
            source_app: "Chrome".to_string(),
            mode: SourceRuleMode::Ignore,
            max_duration_secs: None,
            min_duration_secs: None,
        };
        assert!(!snapshot_allowed_by_rule(&short_video, Some(&ignore_rule)));

        let filter_rule = SourceRule {
            source_app: "Chrome".to_string(),
            mode: SourceRuleMode::Filter,
            max_duration_secs: Some(600),
            min_duration_secs: Some(30),
        };
        assert!(snapshot_allowed_by_rule(&short_video, Some(&filter_rule)));
        assert!(!snapshot_allowed_by_rule(&long_video, Some(&filter_rule)));

        // Exact boundaries and missing duration.
        let min_exact = snap("Chrome", "Min", "Artist", PlaybackStatus::Playing, Some(30_000), Some(0));
        let max_exact = snap("Chrome", "Max", "Artist", PlaybackStatus::Playing, Some(600_000), Some(0));
        let no_dur = snap("Chrome", "Live", "Artist", PlaybackStatus::Playing, None, Some(0));
        assert!(snapshot_allowed_by_rule(&min_exact, Some(&filter_rule)));
        assert!(snapshot_allowed_by_rule(&max_exact, Some(&filter_rule)));
        assert!(snapshot_allowed_by_rule(&no_dur, Some(&filter_rule)));
    }

    #[test]
    fn explicit_track_and_filter_rules_override_browser_cap() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();
        let long_chrome = snap(
            "Chrome",
            "30 Min Set",
            "DJ",
            PlaybackStatus::Playing,
            Some(1_800_000),
            Some(0),
        );

        let track_rule = SourceRule {
            source_app: "Chrome".to_string(),
            mode: SourceRuleMode::Track,
            max_duration_secs: None,
            min_duration_secs: None,
        };
        tracker.on_snapshot_with_rule(Some(long_chrome.clone()), Some(&track_rule), t0, 100);
        assert!(tracker.active_session().is_some());
        let done = tracker.flush(t0 + Duration::from_secs(40), 140).unwrap();
        assert_eq!(done.outcome, PlayOutcome::Played);

        let filter_rule = SourceRule {
            source_app: "Chrome".to_string(),
            mode: SourceRuleMode::Filter,
            max_duration_secs: Some(3_600),
            min_duration_secs: Some(30),
        };
        tracker.on_snapshot_with_rule(Some(long_chrome), Some(&filter_rule), t0 + Duration::from_secs(50), 150);
        assert!(tracker.active_session().is_some());

        let too_long = snap(
            "Chrome",
            "70 Min Essay",
            "Channel",
            PlaybackStatus::Playing,
            Some(4_200_000),
            Some(0),
        );
        let flushed = tracker.on_snapshot_with_rule(
            Some(too_long),
            Some(&filter_rule),
            t0 + Duration::from_secs(85),
            185,
        );
        assert!(flushed.is_some());
        assert!(tracker.active_session().is_none());
    }

    #[test]
    fn backfills_late_art_hash_without_overwriting_existing() {
        let mut tracker = SessionTracker::new(AppConfig::default());
        let t0 = Instant::now();
        let hash_play = "a".repeat(64);
        let hash_pause = "b".repeat(64);

        // Start Playing with no art.
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Attention", "NewJeans", PlaybackStatus::Playing, Some(180_000), Some(0))),
            t0,
            100,
        );
        assert_eq!(tracker.active_session().unwrap().art_hash, None);

        // Late art arrives while Playing.
        let mut with_art = snap("Spotify.exe", "Attention", "NewJeans", PlaybackStatus::Playing, Some(180_000), Some(2_000));
        with_art.art_hash = Some(hash_play.clone());
        tracker.on_snapshot(Some(with_art), t0 + Duration::from_secs(2), 102);
        assert_eq!(tracker.active_session().unwrap().art_hash.as_deref(), Some(hash_play.as_str()));

        // Subsequent None must not overwrite existing art_hash.
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Attention", "NewJeans", PlaybackStatus::Playing, Some(180_000), Some(4_000))),
            t0 + Duration::from_secs(4),
            104,
        );
        assert_eq!(tracker.active_session().unwrap().art_hash.as_deref(), Some(hash_play.as_str()));

        let done = tracker.flush(t0 + Duration::from_secs(35), 135).unwrap();
        assert_eq!(done.art_hash.as_deref(), Some(hash_play.as_str()));

        // Now verify backfill while Paused.
        tracker.on_snapshot(
            Some(snap("Spotify.exe", "Hype Boy", "NewJeans", PlaybackStatus::Playing, Some(179_000), Some(0))),
            t0 + Duration::from_secs(40),
            140,
        );
        let mut paused_art = snap("Spotify.exe", "Hype Boy", "NewJeans", PlaybackStatus::Paused, Some(179_000), Some(5_000));
        paused_art.art_hash = Some(hash_pause.clone());
        tracker.on_snapshot(Some(paused_art), t0 + Duration::from_secs(45), 145);
        assert_eq!(tracker.active_session().unwrap().art_hash.as_deref(), Some(hash_pause.as_str()));

        let done_paused = tracker.flush(t0 + Duration::from_secs(50), 150).unwrap();
        assert_eq!(done_paused.art_hash.as_deref(), Some(hash_pause.as_str()));
    }
}
