use crate::media::{MediaError, MediaWatcher};
use crate::model::RawMediaSnapshot;

/// Windows System Media Transport Controls (SMTC) watcher stub.
///
/// Phase 1 will wire this to WinRT's
/// `Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager`
/// via the `windows` crate and subscribe to:
/// - `SessionsChanged`
/// - `MediaPropertiesChanged`
/// - `PlaybackInfoChanged`
#[derive(Debug, Default)]
pub struct SmtcWatcher;

impl SmtcWatcher {
    pub fn new() -> Self {
        Self
    }
}

impl MediaWatcher for SmtcWatcher {
    fn name(&self) -> &'static str {
        "windows-smtc (stub)"
    }

    fn snapshot(&self) -> Result<Option<RawMediaSnapshot>, MediaError> {
        Ok(None)
    }
}
