use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::mpsc::Receiver;

use crate::media::{MediaError, MediaWatcher};
use crate::model::RawMediaSnapshot;
use crate::storage::art::ArtCache;

/// Bounded stream handle returned by [`SmtcWatcher::spawn_stream`].
pub struct SmtcStream {
    pub rx: Receiver<Option<RawMediaSnapshot>>,
    stop: Arc<AtomicBool>,
    wake_tx: Option<std::sync::mpsc::SyncSender<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SmtcStream {
    /// Signal the SMTC watcher thread to wake and exit, then join it cleanly.
    pub fn stop_and_join(mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(wake) = self.wake_tx.take() {
            let _ = wake.try_send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SmtcStream {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(wake) = self.wake_tx.take() {
            let _ = wake.try_send(());
        }
    }
}

/// Windows System Media Transport Controls (SMTC) watcher.
///
/// Subscribes to `SessionsChanged`, `MediaPropertiesChanged`, `PlaybackInfoChanged`,
/// and `TimelinePropertiesChanged` on a dedicated MTA background thread and forwards
/// snapshots over a bounded Tokio channel.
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

    /// Spawn the background SMTC watcher thread and return a bounded stream handle.
    pub fn spawn_stream(art_cache: ArtCache) -> Result<SmtcStream, MediaError> {
        platform::spawn_stream(art_cache)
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

/// Maximum character lengths enforced on SMTC metadata strings at ingestion.
#[cfg(any(target_os = "windows", test))]
const MAX_SOURCE_APP_CHARS: usize = 256;
#[cfg(any(target_os = "windows", test))]
const MAX_TITLE_CHARS: usize = 512;
#[cfg(any(target_os = "windows", test))]
const MAX_ARTIST_CHARS: usize = 256;
#[cfg(any(target_os = "windows", test))]
const MAX_ALBUM_CHARS: usize = 256;

/// Per-source timeout backoff settings for stalled media/thumbnail providers.
#[cfg(any(target_os = "windows", test))]
const MAX_CONSECUTIVE_TIMEOUTS: u8 = 2;
#[cfg(any(target_os = "windows", test))]
const SOURCE_TIMEOUT_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(60);
#[cfg(any(target_os = "windows", test))]
const MAX_BACKOFF_ENTRIES: usize = 128;

#[cfg(any(target_os = "windows", test))]
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Strip control and Unicode bidi override characters and truncate on a UTF-8 char boundary.
#[cfg(any(target_os = "windows", test))]
fn truncate_metadata(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&c| !c.is_control() && !is_bidi_control(c))
        .take(max_chars)
        .collect()
}

/// Tracks consecutive WinRT timeouts per normalized source app ID with bounded memory.
#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Default)]
struct SourceTimeoutBackoff {
    entries: std::collections::HashMap<String, (u8, Option<std::time::Instant>)>,
}

#[cfg(any(target_os = "windows", test))]
impl SourceTimeoutBackoff {
    fn prune_expired(&mut self, now: std::time::Instant) {
        self.entries
            .retain(|_, (count, until)| match until {
                Some(deadline) => now < *deadline,
                None => *count > 0,
            });
    }

    fn is_cooling_down(&mut self, source_app: &str, now: std::time::Instant) -> bool {
        let key = source_app.trim().to_ascii_lowercase();
        if let Some((count, until)) = self.entries.get(&key).copied()
            && let Some(deadline) = until
        {
            if now < deadline {
                return true;
            }
            if count >= MAX_CONSECUTIVE_TIMEOUTS {
                self.entries.remove(&key);
            }
        }
        false
    }

    fn record_timeout(&mut self, source_app: &str, now: std::time::Instant) {
        let key = source_app.trim().to_ascii_lowercase();
        if !self.entries.contains_key(&key) && self.entries.len() >= MAX_BACKOFF_ENTRIES {
            self.prune_expired(now);
            if self.entries.len() >= MAX_BACKOFF_ENTRIES {
                // Drop non-cooling single-timeout entries first; otherwise evict one entry.
                self.entries.retain(|_, (_, until)| until.is_some());
                if self.entries.len() >= MAX_BACKOFF_ENTRIES
                    && let Some(first_key) = self.entries.keys().next().cloned()
                {
                    self.entries.remove(&first_key);
                }
            }
        }
        let entry = self.entries.entry(key).or_insert((0, None));
        entry.0 = entry.0.saturating_add(1);
        if entry.0 >= MAX_CONSECUTIVE_TIMEOUTS {
            entry.1 = Some(now + SOURCE_TIMEOUT_COOLDOWN);
        }
    }

    fn record_success(&mut self, source_app: &str) {
        let key = source_app.trim().to_ascii_lowercase();
        self.entries.remove(&key);
    }
}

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
    TimedOut,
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
            ThumbnailFetch::RetryLater | ThumbnailFetch::TimedOut => {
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

    use tokio::sync::mpsc as tokio_mpsc;
    use tracing::{debug, warn};
    use windows::Foundation::{
        AsyncOperationCompletedHandler, EventRegistrationToken, IAsyncOperation,
        TypedEventHandler,
    };
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as SmtcSession,
        GlobalSystemMediaTransportControlsSessionManager as SmtcManager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as SmtcMediaProperties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as SmtcPlaybackStatus,
    };
    use windows::Storage::Streams::DataReader;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    use super::{
        ArtCacheKey, ArtCacheState, MAX_ALBUM_CHARS, MAX_ARTIST_CHARS, MAX_SOURCE_APP_CHARS,
        MAX_TITLE_CHARS, SmtcStream, SourceTimeoutBackoff, ThumbnailFetch, truncate_metadata,
    };
    use crate::media::MediaError;
    use crate::model::{PlaybackStatus, RawMediaSnapshot};
    use crate::storage::art::{ArtCache, MAX_ART_BYTES};
    use crate::tracker::{is_browser_source, is_music_app};

    pub const BACKEND_NAME: &str = "windows-smtc";
    const WAKE_INTERVAL: Duration = Duration::from_secs(2);
    const MANAGER_TIMEOUT: Duration = Duration::from_secs(5);
    const PROPS_TIMEOUT: Duration = Duration::from_millis(1_500);
    const THUMBNAIL_TIMEOUT: Duration = Duration::from_millis(1_500);
    const SNAPSHOT_CHANNEL_CAP: usize = 16;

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
        let mut art_backoff = SourceTimeoutBackoff::default();
        let mut props_backoff = SourceTimeoutBackoff::default();
        Ok(read_best_snapshot(
            &manager,
            art_cache,
            &mut cached_art,
            &mut art_backoff,
            &mut props_backoff,
        ))
    }

    pub fn spawn_stream(art_cache: ArtCache) -> Result<SmtcStream, MediaError> {
        let (out_tx, out_rx) = tokio_mpsc::channel(SNAPSHOT_CHANNEL_CAP);
        let (wake_tx, wake_rx) = mpsc::sync_channel::<()>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let wake_thread = wake_tx.clone();

        let handle = std::thread::Builder::new()
            .name("tumaa-smtc".to_string())
            .spawn(move || {
                if let Err(err) = run_watcher_loop(art_cache, stop_thread, wake_thread, wake_rx, out_tx)
                {
                    warn!("SMTC watcher exited with error: {err}");
                }
            })
            .map_err(|e| MediaError::Unavailable(format!("failed to spawn tumaa-smtc thread: {e}")))?;

        Ok(SmtcStream {
            rx: out_rx,
            stop,
            wake_tx: Some(wake_tx),
            handle: Some(handle),
        })
    }

    fn run_watcher_loop(
        art_cache: ArtCache,
        stop: Arc<AtomicBool>,
        wake_tx: SyncSender<()>,
        wake_rx: mpsc::Receiver<()>,
        out_tx: tokio_mpsc::Sender<Option<RawMediaSnapshot>>,
    ) -> Result<(), MediaError> {
        let _com = ComGuard::init_mta()?;
        let manager = request_manager()?;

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
        let mut art_backoff = SourceTimeoutBackoff::default();
        let mut props_backoff = SourceTimeoutBackoff::default();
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

            let snap = read_best_snapshot(
                &manager,
                Some(&art_cache),
                &mut cached_art,
                &mut art_backoff,
                &mut props_backoff,
            );
            let is_playing = snap
                .as_ref()
                .is_some_and(|s| s.status == PlaybackStatus::Playing);
            let changed = last_sent.as_ref() != Some(&snap);

            if changed || is_playing {
                match out_tx.try_send(snap.clone()) {
                    Ok(()) => last_sent = Some(snap),
                    Err(tokio_mpsc::error::TrySendError::Full(_)) => {
                        debug!("SMTC snapshot channel full; dropping intermediate snapshot");
                    }
                    Err(tokio_mpsc::error::TrySendError::Closed(_)) => break,
                }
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
        match wait_async_with_timeout(&op, MANAGER_TIMEOUT) {
            AsyncWaitResult::Ready(mgr) => Ok(mgr),
            AsyncWaitResult::TimedOut => Err(MediaError::Unavailable(
                "SMTC manager request timed out".to_string(),
            )),
            AsyncWaitResult::Failed => Err(MediaError::Unavailable(
                "SMTC manager unavailable".to_string(),
            )),
        }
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
        art_backoff: &mut SourceTimeoutBackoff,
        props_backoff: &mut SourceTimeoutBackoff,
    ) -> Option<RawMediaSnapshot> {
        let current_app = manager
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok())
            .map(|h| truncate_metadata(&h.to_string(), MAX_SOURCE_APP_CHARS));

        let sessions = manager.GetSessions().ok()?;
        let count = sessions.Size().ok()?;
        let mut best: Option<Candidate> = None;

        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let source_app = session
                .SourceAppUserModelId()
                .map(|h| truncate_metadata(&h.to_string(), MAX_SOURCE_APP_CHARS))
                .unwrap_or_default();
            let status = session
                .GetPlaybackInfo()
                .and_then(|info| info.PlaybackStatus())
                .map(map_status)
                .unwrap_or(PlaybackStatus::Unknown);

            let check_now = Instant::now();
            let props = if props_backoff.is_cooling_down(&source_app, check_now) {
                None
            } else {
                match session.TryGetMediaPropertiesAsync() {
                    Ok(op) => match wait_async_with_timeout(&op, PROPS_TIMEOUT) {
                        AsyncWaitResult::Ready(p) => {
                            props_backoff.record_success(&source_app);
                            Some(p)
                        }
                        AsyncWaitResult::TimedOut => {
                            debug!(source = ?source_app, "SMTC TryGetMediaPropertiesAsync timed out");
                            props_backoff.record_timeout(&source_app, Instant::now());
                            None
                        }
                        AsyncWaitResult::Failed => None,
                    },
                    Err(_) => None,
                }
            };
            let title = props
                .as_ref()
                .and_then(|p| p.Title().ok())
                .map(|h| truncate_metadata(&h.to_string(), MAX_TITLE_CHARS))
                .unwrap_or_default();
            let artist = props
                .as_ref()
                .and_then(|p| p.Artist().ok())
                .map(|h| truncate_metadata(&h.to_string(), MAX_ARTIST_CHARS))
                .unwrap_or_default();
            let album = props
                .as_ref()
                .and_then(|p| p.AlbumTitle().ok())
                .map(|h| truncate_metadata(&h.to_string(), MAX_ALBUM_CHARS))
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

        let now = Instant::now();
        let art_hash = if best.status == PlaybackStatus::Stopped {
            None
        } else if let Some(cache) = art_cache {
            if art_backoff.is_cooling_down(&best.source_app, now) {
                None
            } else {
                let key = ArtCacheKey::new(&best.source_app, &best.title, &best.artist);
                let src = best.source_app.clone();
                cached_art.resolve(key, now, || match best.props.as_ref() {
                    Some(p) => {
                        let outcome = read_and_cache_thumbnail(p, cache);
                        match &outcome {
                            ThumbnailFetch::TimedOut => {
                                art_backoff.record_timeout(&src, Instant::now());
                            }
                            ThumbnailFetch::Cached(_) | ThumbnailFetch::TerminalReject => {
                                art_backoff.record_success(&src);
                            }
                            ThumbnailFetch::RetryLater => {}
                        }
                        outcome
                    }
                    None => ThumbnailFetch::RetryLater,
                })
            }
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

    enum AsyncWaitResult<T> {
        Ready(T),
        TimedOut,
        Failed,
    }

    fn wait_async_with_timeout<T>(op: &IAsyncOperation<T>, timeout: Duration) -> AsyncWaitResult<T>
    where
        T: windows::core::RuntimeType + 'static,
    {
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let handler = AsyncOperationCompletedHandler::new(move |_, _| {
            let _ = tx.try_send(());
            Ok(())
        });
        if op.SetCompleted(&handler).is_err() {
            return AsyncWaitResult::Failed;
        }
        match rx.recv_timeout(timeout) {
            Ok(()) => match op.GetResults() {
                Ok(val) => AsyncWaitResult::Ready(val),
                Err(_) => AsyncWaitResult::Failed,
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = op.Cancel();
                AsyncWaitResult::TimedOut
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => AsyncWaitResult::Failed,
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
        let stream = match wait_async_with_timeout(&stream_op, THUMBNAIL_TIMEOUT) {
            AsyncWaitResult::Ready(s) => s,
            AsyncWaitResult::TimedOut => {
                debug!("SMTC thumbnail OpenReadAsync timed out");
                return ThumbnailFetch::TimedOut;
            }
            AsyncWaitResult::Failed => {
                debug!("SMTC thumbnail stream read failed");
                return ThumbnailFetch::RetryLater;
            }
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
        let loaded_async: IAsyncOperation<u32> = match windows::core::Interface::cast(&loaded_op) {
            Ok(op) => op,
            Err(err) => {
                debug!(error = ?err, "SMTC thumbnail LoadAsync cast failed");
                return ThumbnailFetch::RetryLater;
            }
        };
        let loaded = match wait_async_with_timeout(&loaded_async, THUMBNAIL_TIMEOUT) {
            AsyncWaitResult::Ready(n) => n,
            AsyncWaitResult::TimedOut => {
                debug!("SMTC thumbnail LoadAsync timed out");
                return ThumbnailFetch::TimedOut;
            }
            AsyncWaitResult::Failed => {
                debug!("SMTC thumbnail LoadAsync failed");
                return ThumbnailFetch::RetryLater;
            }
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
                debug!(error = ?err, "failed to cache album art thumbnail; will retry");
                ThumbnailFetch::RetryLater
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

    use tokio::sync::mpsc;

    use super::SmtcStream;
    use crate::media::MediaError;
    use crate::model::RawMediaSnapshot;
    use crate::storage::art::ArtCache;

    pub const BACKEND_NAME: &str = "windows-smtc (unsupported OS)";

    pub fn snapshot_once(_art_cache: Option<&ArtCache>) -> Result<Option<RawMediaSnapshot>, MediaError> {
        Ok(None)
    }

    pub fn spawn_stream(_art_cache: ArtCache) -> Result<SmtcStream, MediaError> {
        let (_tx, rx) = mpsc::channel(1);
        Ok(SmtcStream {
            rx,
            stop: Arc::new(AtomicBool::new(false)),
            wake_tx: None,
            handle: None,
        })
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

    #[test]
    fn truncates_metadata_on_utf8_boundaries_and_strips_controls_and_bidi() {
        assert_eq!(truncate_metadata("Hello\0\x1b[31m\n\r\tWorld", 50), "Hello[31mWorld");
        assert_eq!(truncate_metadata("abc\u{202E}def\u{2066}ghi", 50), "abcdefghi");
        assert_eq!(truncate_metadata("abcdef", 4), "abcd");
        assert_eq!(truncate_metadata("🎵🎶🎼🎧", 2), "🎵🎶");
        assert_eq!(truncate_metadata("日本語テスト", 3), "日本語");
    }

    #[test]
    fn caps_timeout_backoff_map_size() {
        let mut backoff = SourceTimeoutBackoff::default();
        let t0 = Instant::now();
        for i in 0..(MAX_BACKOFF_ENTRIES + 50) {
            backoff.record_timeout(&format!("app-{i}"), t0);
        }
        assert!(backoff.entries.len() <= MAX_BACKOFF_ENTRIES);
    }

    #[test]
    fn backs_off_source_after_consecutive_timeouts_and_resets() {
        let mut backoff = SourceTimeoutBackoff::default();
        let t0 = Instant::now();

        assert!(!backoff.is_cooling_down("Chrome", t0));
        backoff.record_timeout("Chrome", t0);
        assert!(!backoff.is_cooling_down("Chrome", t0));

        // Second consecutive timeout triggers cooldown.
        backoff.record_timeout("chrome", t0 + Duration::from_secs(1));
        assert!(backoff.is_cooling_down("Chrome", t0 + Duration::from_secs(10)));

        // Cooldown expires after SOURCE_TIMEOUT_COOLDOWN.
        assert!(!backoff.is_cooling_down(
            "Chrome",
            t0 + Duration::from_secs(1) + SOURCE_TIMEOUT_COOLDOWN
        ));

        // Success clears timeout count immediately.
        backoff.record_timeout("Edge", t0);
        backoff.record_success("EDGE");
        backoff.record_timeout("Edge", t0);
        assert!(!backoff.is_cooling_down("Edge", t0));
    }
}
