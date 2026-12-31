use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::mpsc::UnboundedReceiver;

use crate::media::{MediaError, MediaWatcher};
use crate::model::RawMediaSnapshot;
use crate::storage::art::ArtCache;

/// Windows System Media Transport Controls (SMTC) watcher.
///
/// Subscribes to `SessionsChanged`, `MediaPropertiesChanged`, `PlaybackInfoChanged`,
/// and `TimelinePropertiesChanged` on a dedicated MTA background thread and forwards
/// snapshots over a Tokio unbounded channel.
#[derive(Debug, Clone, Default)]
pub struct SmtcWatcher {
    art_cache: Option<ArtCache>,
}

impl SmtcWatcher {
    pub fn new() -> Self {
        Self { art_cache: None }
    }

    pub fn with_art_cache(art_cache: ArtCache) -> Self {
        Self {
            art_cache: Some(art_cache),
        }
    }

    /// Spawn the background SMTC watcher thread and return a receiver of live snapshots.
    pub fn spawn_stream(
        art_cache: ArtCache,
        stop: Arc<AtomicBool>,
    ) -> UnboundedReceiver<Option<RawMediaSnapshot>> {
        platform::spawn_stream(art_cache, stop)
    }
}

impl MediaWatcher for SmtcWatcher {
    fn name(&self) -> &'static str {
        platform::BACKEND_NAME
    }

    fn snapshot(&self) -> Result<Option<RawMediaSnapshot>, MediaError> {
        platform::snapshot_once(self.art_cache.as_ref())
    }
}

/// Maximum thumbnail fetch attempts for a single track when SMTC returns no image yet.
#[cfg(any(target_os = "windows", test))]
const MAX_ART_RETRIES: u8 = 6;

/// Minimum cooldown between retry attempts so event bursts do not exhaust retries instantly.
#[cfg(any(target_os = "windows", test))]
const MIN_ART_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1_000);

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ArtCacheKey {
    source_app: String,
    title: String,
    artist: String,
}

#[cfg(any(target_os = "windows", test))]
impl ArtCacheKey {
    fn new(source_app: &str, title: &str, artist: &str) -> Self {
        Self {
            source_app: source_app.trim().to_ascii_lowercase(),
            title: title.trim().to_ascii_lowercase(),
            artist: artist.trim().to_ascii_lowercase(),
        }
    }
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ThumbnailFetch {
    Cached(String),
    RetryLater,
    TerminalReject,
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Default)]
struct ArtCacheState {
    key: Option<ArtCacheKey>,
    hash: Option<String>,
    attempts: u8,
    exhausted: bool,
    last_attempt: Option<std::time::Instant>,
}

#[cfg(any(target_os = "windows", test))]
impl ArtCacheState {
    fn reset(&mut self) {
        self.key = None;
        self.hash = None;
        self.attempts = 0;
        self.exhausted = false;
        self.last_attempt = None;
    }

    fn resolve<F>(
        &mut self,
        key: ArtCacheKey,
        now: std::time::Instant,
        fetch: F,
    ) -> Option<String>
    where
        F: FnOnce() -> ThumbnailFetch,
    {
        let same_key = self.key.as_ref() == Some(&key);
        if same_key && (self.hash.is_some() || self.exhausted || self.attempts >= MAX_ART_RETRIES) {
            return self.hash.clone();
        }
        if same_key
            && self.hash.is_none()
            && self
                .last_attempt
                .is_some_and(|prev| now.saturating_duration_since(prev) < MIN_ART_RETRY_INTERVAL)
        {
            return None;
        }

        let attempt = if same_key {
            self.attempts.saturating_add(1)
        } else {
            1
        };

        self.key = Some(key);
        self.attempts = attempt;
        self.last_attempt = Some(now);

        match fetch() {
            ThumbnailFetch::Cached(hash) => {
                if attempt > 1 {
                    tracing::debug!(attempt, "SMTC thumbnail recovered on retry");
                }
                self.hash = Some(hash.clone());
                self.exhausted = false;
                Some(hash)
            }
            ThumbnailFetch::RetryLater => {
                self.hash = None;
                self.exhausted = attempt >= MAX_ART_RETRIES;
                if self.exhausted {
                    tracing::debug!(attempts = attempt, "SMTC thumbnail retries exhausted");
                }
                None
            }
            ThumbnailFetch::TerminalReject => {
                self.hash = None;
                self.exhausted = true;
                tracing::debug!(attempt, "SMTC thumbnail terminally rejected");
                None
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, SyncSender};
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc::{self as tokio_mpsc, UnboundedReceiver};
    use tracing::{debug, warn};
    use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as SmtcSession,
        GlobalSystemMediaTransportControlsSessionManager as SmtcManager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as SmtcMediaProperties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as SmtcPlaybackStatus,
    };
    use windows::Storage::Streams::DataReader;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    use super::{ArtCacheKey, ArtCacheState, ThumbnailFetch};
    use crate::media::MediaError;
    use crate::model::{PlaybackStatus, RawMediaSnapshot};
    use crate::storage::art::{ArtCache, MAX_ART_BYTES};
    use crate::tracker::{is_browser_source, is_music_app};

    pub const BACKEND_NAME: &str = "windows-smtc";
    const WAKE_INTERVAL: Duration = Duration::from_secs(2);

    struct ComGuard(bool);

    impl ComGuard {
        fn init_mta() -> Result<Self, MediaError> {
            // SAFETY: Balanced with CoUninitialize on drop when initialization succeeded
            // (S_OK or S_FALSE). RPC_E_CHANGED_MODE means COM is already initialized on this thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self(true))
            } else {
                // RPC_E_CHANGED_MODE (0x80010106) is safe to continue without owning CoUninitialize.
                if hr.0 as u32 == 0x8001_0106 {
                    Ok(Self(false))
                } else {
                    Err(MediaError::Unavailable(format!(
                        "CoInitializeEx failed: {hr:?}"
                    )))
                }
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Matches a successful CoInitializeEx on the same thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    struct SessionSubscription {
        session: SmtcSession,
        media_token: EventRegistrationToken,
        playback_token: EventRegistrationToken,
        timeline_token: EventRegistrationToken,
    }

    impl SessionSubscription {
        fn attach(session: SmtcSession, tx: &SyncSender<()>) -> Option<Self> {
            let tx_media = tx.clone();
            let media_handler = TypedEventHandler::new(move |_, _| {
                let _ = tx_media.try_send(());
                Ok(())
            });
            let media_token = session.MediaPropertiesChanged(&media_handler).ok()?;

            let tx_play = tx.clone();
            let playback_handler = TypedEventHandler::new(move |_, _| {
                let _ = tx_play.try_send(());
                Ok(())
            });
            let playback_token = match session.PlaybackInfoChanged(&playback_handler) {
                Ok(tok) => tok,
                Err(_) => {
                    let _ = session.RemoveMediaPropertiesChanged(media_token);
                    return None;
                }
            };

            let tx_time = tx.clone();
            let timeline_handler = TypedEventHandler::new(move |_, _| {
                let _ = tx_time.try_send(());
                Ok(())
            });
            let timeline_token = match session.TimelinePropertiesChanged(&timeline_handler) {
                Ok(tok) => tok,
                Err(_) => {
                    let _ = session.RemoveMediaPropertiesChanged(media_token);
                    let _ = session.RemovePlaybackInfoChanged(playback_token);
                    return None;
                }
            };

            Some(Self {
                session,
                media_token,
                playback_token,
                timeline_token,
            })
        }
    }

    impl Drop for SessionSubscription {
        fn drop(&mut self) {
            let _ = self.session.RemoveMediaPropertiesChanged(self.media_token);
            let _ = self.session.RemovePlaybackInfoChanged(self.playback_token);
            let _ = self
                .session
                .RemoveTimelinePropertiesChanged(self.timeline_token);
        }
    }

    pub fn snapshot_once(art_cache: Option<&ArtCache>) -> Result<Option<RawMediaSnapshot>, MediaError> {
        let _com = ComGuard::init_mta()?;
        let manager = request_manager()?;
        let mut cached_art = ArtCacheState::default();
        Ok(read_best_snapshot(&manager, art_cache, &mut cached_art))
    }

    pub fn spawn_stream(
        art_cache: ArtCache,
        stop: Arc<AtomicBool>,
    ) -> UnboundedReceiver<Option<RawMediaSnapshot>> {
        let (out_tx, out_rx) = tokio_mpsc::unbounded_channel();

        std::thread::Builder::new()
            .name("tumaa-smtc".to_string())
            .spawn(move || {
                if let Err(err) = run_watcher_loop(art_cache, stop, out_tx) {
                    warn!("SMTC watcher exited with error: {err}");
                }
            })
            .expect("failed to spawn tumaa-smtc thread");

        out_rx
    }

    fn run_watcher_loop(
        art_cache: ArtCache,
        stop: Arc<AtomicBool>,
        out_tx: tokio_mpsc::UnboundedSender<Option<RawMediaSnapshot>>,
    ) -> Result<(), MediaError> {
        let _com = ComGuard::init_mta()?;
        let manager = request_manager()?;

        let (wake_tx, wake_rx) = mpsc::sync_channel::<()>(1);
        let sessions_changed = Arc::new(AtomicBool::new(true));

        let wake_sessions = wake_tx.clone();
        let dirty_flag = sessions_changed.clone();
        let sessions_handler = TypedEventHandler::new(move |_, _| {
            dirty_flag.store(true, Ordering::Release);
            let _ = wake_sessions.try_send(());
            Ok(())
        });
        let sessions_token = manager
            .SessionsChanged(&sessions_handler)
            .map_err(|e| MediaError::Unavailable(format!("SessionsChanged subscribe failed: {e}")))?;

        let mut subscriptions: Vec<SessionSubscription> = Vec::new();
        let mut cached_art = ArtCacheState::default();
        let mut last_sent: Option<Option<RawMediaSnapshot>> = None;

        while !stop.load(Ordering::Acquire) {
            if sessions_changed.swap(false, Ordering::AcqRel) {
                subscriptions.clear();
                if let Ok(sessions) = manager.GetSessions() {
                    let count = sessions.Size().unwrap_or(0);
                    for i in 0..count {
                        if let Ok(session) = sessions.GetAt(i)
                            && let Some(sub) = SessionSubscription::attach(session, &wake_tx)
                        {
                            subscriptions.push(sub);
                        }
                    }
                    debug!(session_count = subscriptions.len(), "rebound SMTC session handlers");
                }
            }

            let snap = read_best_snapshot(&manager, Some(&art_cache), &mut cached_art);
            let is_playing = snap
                .as_ref()
                .is_some_and(|s| s.status == PlaybackStatus::Playing);
            let changed = last_sent.as_ref() != Some(&snap);

            if changed || is_playing {
                if out_tx.send(snap.clone()).is_err() {
                    break;
                }
                last_sent = Some(snap);
            }

            let _ = wake_rx.recv_timeout(WAKE_INTERVAL);
        }

        drop(subscriptions);
        let _ = manager.RemoveSessionsChanged(sessions_token);
        Ok(())
    }

    fn request_manager() -> Result<SmtcManager, MediaError> {
        let op = SmtcManager::RequestAsync()
            .map_err(|e| MediaError::Unavailable(format!("SMTC RequestAsync failed: {e}")))?;
        op.get()
            .map_err(|e| MediaError::Unavailable(format!("SMTC manager unavailable: {e}")))
    }

    struct Candidate {
        priority: (u8, u8, u8, u8),
        session: SmtcSession,
        source_app: String,
        status: PlaybackStatus,
        props: Option<SmtcMediaProperties>,
        title: String,
        artist: String,
        album: Option<String>,
    }

    fn read_best_snapshot(
        manager: &SmtcManager,
        art_cache: Option<&ArtCache>,
        cached_art: &mut ArtCacheState,
    ) -> Option<RawMediaSnapshot> {
        let current_app = manager
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok())
            .map(|h| h.to_string());

        let sessions = manager.GetSessions().ok()?;
        let count = sessions.Size().ok()?;
        let mut best: Option<Candidate> = None;

        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let source_app = session
                .SourceAppUserModelId()
                .map(|h| h.to_string())
                .unwrap_or_default();
            let status = session
                .GetPlaybackInfo()
                .and_then(|info| info.PlaybackStatus())
                .map(map_status)
                .unwrap_or(PlaybackStatus::Unknown);

            let props = session
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| op.get().ok());
            let title = props
                .as_ref()
                .and_then(|p| p.Title().ok())
                .map(|h| h.to_string())
                .unwrap_or_default();
            let artist = props
                .as_ref()
                .and_then(|p| p.Artist().ok())
                .map(|h| h.to_string())
                .unwrap_or_default();
            let album = props
                .as_ref()
                .and_then(|p| p.AlbumTitle().ok())
                .map(|h| h.to_string())
                .filter(|s| !s.trim().is_empty());

            let status_rank = match status {
                PlaybackStatus::Playing => 3,
                PlaybackStatus::Paused => 2,
                PlaybackStatus::Stopped | PlaybackStatus::Unknown => 1,
            };
            let title_rank = u8::from(!title.trim().is_empty());
            let app_rank = if is_music_app(&source_app) {
                3
            } else if is_browser_source(&source_app) {
                1
            } else {
                2
            };
            let current_rank = u8::from(current_app.as_deref() == Some(source_app.as_str()));

            let candidate = Candidate {
                priority: (status_rank, title_rank, app_rank, current_rank),
                session,
                source_app,
                status,
                props,
                title,
                artist,
                album,
            };

            if best
                .as_ref()
                .is_none_or(|b| candidate.priority > b.priority)
            {
                best = Some(candidate);
            }
        }

        let Some(best) = best else {
            cached_art.reset();
            return None;
        };
        if best.title.trim().is_empty() {
            cached_art.reset();
            return None;
        }

        let (duration_ms, position_ms) = read_timeline(&best.session);

        let art_hash = if best.status == PlaybackStatus::Stopped {
            None
        } else if let Some(cache) = art_cache {
            let key = ArtCacheKey::new(&best.source_app, &best.title, &best.artist);
            cached_art.resolve(key, Instant::now(), || match best.props.as_ref() {
                Some(p) => read_and_cache_thumbnail(p, cache),
                None => ThumbnailFetch::RetryLater,
            })
        } else {
            None
        };

        Some(RawMediaSnapshot {
            source_app: best.source_app,
            title: best.title,
            artist: best.artist,
            album: best.album,
            duration_ms,
            position_ms,
            status: best.status,
            art_hash,
        })
    }

    fn read_timeline(session: &SmtcSession) -> (Option<u64>, Option<u64>) {
        let Ok(timeline) = session.GetTimelineProperties() else {
            return (None, None);
        };
        let start = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
        let end = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
        let pos = timeline.Position().map(|t| t.Duration).unwrap_or(0);

        let duration_ms = ticks_to_ms(end.saturating_sub(start));
        let position_ms = ticks_to_ms(pos.saturating_sub(start));
        (duration_ms, position_ms)
    }

    fn ticks_to_ms(ticks: i64) -> Option<u64> {
        if ticks <= 0 {
            None
        } else {
            Some((ticks / 10_000) as u64)
        }
    }

    fn read_and_cache_thumbnail(props: &SmtcMediaProperties, cache: &ArtCache) -> ThumbnailFetch {
        let Some(thumb_ref) = props
            .Thumbnail()
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail unavailable"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        let Some(stream_op) = thumb_ref
            .OpenReadAsync()
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail OpenReadAsync failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        let Some(stream) = stream_op
            .get()
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail stream read failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        let Some(size) = stream
            .Size()
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail Size() failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        if size == 0 {
            debug!("SMTC thumbnail stream is empty");
            return ThumbnailFetch::RetryLater;
        }
        if size > MAX_ART_BYTES as u64 {
            debug!(size, max_bytes = MAX_ART_BYTES, "SMTC thumbnail exceeds max size");
            return ThumbnailFetch::TerminalReject;
        }
        let Some(input) = stream
            .GetInputStreamAt(0)
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail GetInputStreamAt failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        let Some(reader) = DataReader::CreateDataReader(&input)
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail CreateDataReader failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        let Some(loaded_op) = reader
            .LoadAsync(size as u32)
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail LoadAsync start failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        let Some(loaded) = loaded_op
            .get()
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail LoadAsync failed"))
            .ok()
        else {
            return ThumbnailFetch::RetryLater;
        };
        if loaded == 0 || loaded != size as u32 {
            debug!(loaded, expected = size, "SMTC thumbnail stream truncated or empty");
            return ThumbnailFetch::RetryLater;
        }

        let mut bytes = vec![0u8; loaded as usize];
        if reader
            .ReadBytes(&mut bytes)
            .inspect_err(|err| debug!(error = ?err, "SMTC thumbnail ReadBytes failed"))
            .is_err()
        {
            return ThumbnailFetch::RetryLater;
        }

        if ArtCache::detect_extension(&bytes).is_none() {
            debug!("SMTC thumbnail rejected due to unsupported image format");
            return ThumbnailFetch::TerminalReject;
        }

        match cache.store_bytes(&bytes) {
            Ok(Some(hash)) => ThumbnailFetch::Cached(hash),
            Ok(None) => ThumbnailFetch::TerminalReject,
            Err(err) => {
                debug!(error = ?err, "failed to cache album art thumbnail");
                ThumbnailFetch::TerminalReject
            }
        }
    }

    fn map_status(status: SmtcPlaybackStatus) -> PlaybackStatus {
        match status {
            SmtcPlaybackStatus::Playing => PlaybackStatus::Playing,
            SmtcPlaybackStatus::Paused => PlaybackStatus::Paused,
            SmtcPlaybackStatus::Stopped | SmtcPlaybackStatus::Closed => PlaybackStatus::Stopped,
            _ => PlaybackStatus::Unknown,
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use tokio::sync::mpsc::{self, UnboundedReceiver};

    use crate::media::MediaError;
    use crate::model::RawMediaSnapshot;
    use crate::storage::art::ArtCache;

    pub const BACKEND_NAME: &str = "windows-smtc (unsupported OS)";

    pub fn snapshot_once(_art_cache: Option<&ArtCache>) -> Result<Option<RawMediaSnapshot>, MediaError> {
        Ok(None)
    }

    pub fn spawn_stream(
        _art_cache: ArtCache,
        _stop: Arc<AtomicBool>,
    ) -> UnboundedReceiver<Option<RawMediaSnapshot>> {
        let (_tx, rx) = mpsc::unbounded_channel();
        rx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn key(source: &str, title: &str, artist: &str) -> ArtCacheKey {
        ArtCacheKey::new(source, title, artist)
    }

    #[test]
    fn retries_missing_thumbnail_with_cooldown_and_caches_once_available() {
        let mut state = ArtCacheState::default();
        let mut calls = 0;
        let t0 = Instant::now();

        // First attempt misses.
        assert_eq!(
            state.resolve(key("Spotify.exe", "Attention", "NewJeans"), t0, || {
                calls += 1;
                ThumbnailFetch::RetryLater
            }),
            None
        );
        assert_eq!(calls, 1);

        // Burst callbacks inside cooldown do not fetch or burn attempts.
        assert_eq!(
            state.resolve(
                key("  spotify.exe ", "attention", "NEWJEANS"),
                t0 + Duration::from_millis(200),
                || {
                    calls += 1;
                    ThumbnailFetch::RetryLater
                }
            ),
            None
        );
        assert_eq!(calls, 1);

        // After cooldown elapses, retry succeeds and caches the hash.
        let hash = "a".repeat(64);
        assert_eq!(
            state.resolve(
                key("Spotify.exe", "Attention", "NewJeans"),
                t0 + MIN_ART_RETRY_INTERVAL,
                || {
                    calls += 1;
                    ThumbnailFetch::Cached(hash.clone())
                }
            ),
            Some(hash.clone())
        );
        assert_eq!(calls, 2);

        // Subsequent calls return cached hash without re-fetching.
        assert_eq!(
            state.resolve(
                key("Spotify.exe", "Attention", "NewJeans"),
                t0 + MIN_ART_RETRY_INTERVAL * 5,
                || {
                    calls += 1;
                    ThumbnailFetch::Cached("b".repeat(64))
                }
            ),
            Some(hash)
        );
        assert_eq!(calls, 2);
    }

    #[test]
    fn stops_on_terminal_reject_and_max_retries_then_resets() {
        let mut state = ArtCacheState::default();
        let mut calls = 0;
        let t0 = Instant::now();

        // Terminal rejection stops retrying after a single attempt.
        assert_eq!(
            state.resolve(key("Chrome", "Huge Video", "Channel"), t0, || {
                calls += 1;
                ThumbnailFetch::TerminalReject
            }),
            None
        );
        assert_eq!(
            state.resolve(
                key("Chrome", "Huge Video", "Channel"),
                t0 + MIN_ART_RETRY_INTERVAL * 10,
                || {
                    calls += 1;
                    ThumbnailFetch::Cached("d".repeat(64))
                }
            ),
            None
        );
        assert_eq!(calls, 1);

        // Changing artist resets state and retries up to MAX_ART_RETRIES.
        let mut now = t0 + MIN_ART_RETRY_INTERVAL * 20;
        for _ in 0..(MAX_ART_RETRIES + 3) {
            assert_eq!(
                state.resolve(key("Chrome", "Huge Video", "Other Artist"), now, || {
                    calls += 1;
                    ThumbnailFetch::RetryLater
                }),
                None
            );
            now += MIN_ART_RETRY_INTERVAL;
        }
        assert_eq!(calls, 1 + MAX_ART_RETRIES as usize);

        // Resetting (e.g. player stopped) allows retrying the same track later.
        state.reset();
        let hash = "c".repeat(64);
        assert_eq!(
            state.resolve(key("Chrome", "Huge Video", "Other Artist"), now, || {
                calls += 1;
                ThumbnailFetch::Cached(hash.clone())
            }),
            Some(hash)
        );
        assert_eq!(calls, 2 + MAX_ART_RETRIES as usize);
    }
}
