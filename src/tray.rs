/// Actions triggered from the Windows system tray icon menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenDashboard,
    TogglePause,
    Quit,
}

/// Placeholder handle for the dedicated Win32 tray icon thread (Phase 3).
#[derive(Debug, Default)]
pub struct TrayHandle {
    paused: bool,
}

impl TrayHandle {
    pub fn new() -> Self {
        Self { paused: false }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn apply(&mut self, action: TrayAction) {
        if action == TrayAction::TogglePause {
            self.paused = !self.paused;
        }
    }
}
