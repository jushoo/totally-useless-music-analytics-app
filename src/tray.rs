use std::fmt;
use std::path::Path;

/// Maximum notification-area tooltip length on Windows (UTF-16 code units).
pub const MAX_TOOLTIP_UTF16_LEN: usize = 127;

/// Derive a deterministic per-session Windows mutex name scoped to `data_dir`.
pub fn mutex_name_for_data_dir(data_dir: &Path) -> String {
    let canonical = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let normalized = canonical.to_string_lossy().to_ascii_lowercase();
    let hash = blake3::hash(normalized.as_bytes()).to_hex();
    format!("Local\\TUMAA-SingleInstance-{}", &hash[..16])
}

/// Actions triggered from the Windows system tray icon or context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenDashboard,
    TogglePause,
    ToggleAutostart,
    Quit,
}

/// UI synchronization updates sent from the Tokio coordinator to the Win32 STA tray thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayUiUpdate {
    SetPaused(bool),
    SetAutostart(bool),
    SetTooltip(String),
}

/// Result of attempting to acquire the single-instance daemon mutex.
#[derive(Debug)]
pub enum SingleInstanceResult {
    Acquired(SingleInstanceGuard),
    AlreadyRunning,
}

/// Errors produced by tray initialization or single-instance setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayError {
    Platform(String),
    Unsupported,
}

impl fmt::Display for TrayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Platform(msg) => write!(f, "tray error: {msg}"),
            Self::Unsupported => write!(f, "system tray is only supported on Windows"),
        }
    }
}

impl std::error::Error for TrayError {}

/// Format and safely truncate the tray icon tooltip for Win32's 127 UTF-16 code-unit limit.
pub fn format_tooltip(paused: bool, now_playing: Option<(&str, &str)>) -> String {
    let raw = if paused {
        "TUMAA — Paused".to_string()
    } else if let Some((artist, title)) = now_playing {
        let a = strip_control_chars(artist.trim());
        let t = strip_control_chars(title.trim());
        if t.is_empty() {
            "TUMAA — Tracking".to_string()
        } else if a.is_empty() {
            format!("TUMAA — {t}")
        } else {
            format!("TUMAA — {a} – {t}")
        }
    } else {
        "TUMAA — Tracking".to_string()
    };

    truncate_utf16(&raw, MAX_TOOLTIP_UTF16_LEN)
}

fn strip_control_chars(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn truncate_utf16(input: &str, max_units: usize) -> String {
    if input.encode_utf16().count() <= max_units {
        return input.to_string();
    }
    if max_units == 0 {
        return String::new();
    }
    let ellipsis = '…';
    let budget = max_units.saturating_sub(ellipsis.len_utf16());
    let mut out = String::new();
    let mut used = 0usize;
    for ch in input.chars() {
        let len = ch.len_utf16();
        if used + len > budget {
            break;
        }
        out.push(ch);
        used += len;
    }
    out.push(ellipsis);
    out
}

/// Generate a crisp 32x32 RGBA monochrome circle/vinyl icon matching the dashboard logo.
pub fn generate_vinyl_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size: u32 = 32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = (size as f32 - 1.0) * 0.5;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;

            if dist > 14.5 {
                // Transparent outside the outer disc.
                continue;
            }

            let is_outer_edge = dist >= 12.2;
            let is_center_hole = dist <= 3.0;
            let angle = dy.atan2(dx);
            let is_groove_arc = (7.2..=9.2).contains(&dist)
                && (-std::f32::consts::FRAC_PI_2..=0.0).contains(&angle);

            if is_outer_edge || is_center_hole || is_groove_arc {
                // Pure off-white detail ring & groove on crisp dark vinyl circle.
                rgba[idx] = 250;
                rgba[idx + 1] = 250;
                rgba[idx + 2] = 250;
                rgba[idx + 3] = 255;
            } else {
                // Charcoal/black disc body matching monochrome brand mark.
                rgba[idx] = 18;
                rgba[idx + 1] = 18;
                rgba[idx + 2] = 21;
                rgba[idx + 3] = 255;
            }
        }
    }

    (rgba, size, size)
}

/// Handle used by the Tokio coordinator to push updates or request exit on the Win32 STA thread.
#[derive(Debug, Clone)]
pub struct TrayUiProxy {
    #[cfg(target_os = "windows")]
    ui_tx: std::sync::mpsc::SyncSender<TrayUiUpdate>,
    #[cfg(target_os = "windows")]
    main_thread_id: u32,
    #[cfg(target_os = "windows")]
    alive: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl TrayUiProxy {
    pub fn send(&self, update: TrayUiUpdate) {
        platform::send_ui_update(self, update);
    }

    pub fn quit(&self) {
        platform::post_quit(self);
    }
}

/// RAII handle holding the Windows per-session single-instance mutex.
#[derive(Debug)]
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: isize,
}

impl SingleInstanceGuard {
    pub fn acquire(data_dir: &Path) -> Result<SingleInstanceResult, TrayError> {
        platform::acquire_single_instance(data_dir)
    }
}

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            // SAFETY: `self.handle` was acquired from `CreateMutexW` and is closed once on drop.
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(
                    windows::Win32::Foundation::HANDLE(self.handle as *mut core::ffi::c_void),
                );
            }
        }
    }
}

/// Attach to the parent console process in Windows release builds so CLI subcommands print output.
pub fn attach_parent_console() {
    platform::attach_parent_console();
}

/// Run the Win32 STA system tray message loop on the current thread.
///
/// Invokes `on_ready` with the action receiver and UI proxy once the tray icon and message queue
/// are ready so the caller can spawn the background Tokio runtime safely.
pub fn run_windows_tray_loop<F>(initial_autostart: bool, on_ready: F) -> Result<(), TrayError>
where
    F: FnOnce(tokio::sync::mpsc::Receiver<TrayAction>, TrayUiProxy),
{
    platform::run_tray_loop(initial_autostart, on_ready)
}

#[cfg(target_os = "windows")]
mod platform {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc as std_mpsc};
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc as tokio_mpsc;
    use tray_icon::TrayIcon;
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, WPARAM,
    };
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };
    #[cfg(not(debug_assertions))]
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
        TranslateMessage, WM_APP, WM_QUIT,
    };
    use windows::core::PCWSTR;

    use super::{
        SingleInstanceGuard, SingleInstanceResult, TrayAction, TrayError, TrayUiProxy,
        TrayUiUpdate, generate_vinyl_icon_rgba, mutex_name_for_data_dir,
    };

    const WM_TUMAA_UI_UPDATE: u32 = WM_APP + 1;
    const LEFT_CLICK_DEBOUNCE: Duration = Duration::from_millis(500);
    const CHANNEL_CAP: usize = 64;

    struct AliveGuard(Arc<AtomicBool>);

    impl Drop for AliveGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    struct StaComGuard(bool);

    impl StaComGuard {
        fn init() -> Result<Self, TrayError> {
            // SAFETY: Balanced with CoUninitialize on drop when initialization succeeded.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if hr.is_ok() {
                Ok(Self(true))
            } else if hr.0 as u32 == 0x8001_0106 {
                // RPC_E_CHANGED_MODE: COM already initialized on this thread.
                Ok(Self(false))
            } else {
                Err(TrayError::Platform(format!(
                    "STA CoInitializeEx failed: {hr:?}"
                )))
            }
        }
    }

    impl Drop for StaComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Matches successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    pub fn acquire_single_instance(data_dir: &Path) -> Result<SingleInstanceResult, TrayError> {
        let mutex_name = mutex_name_for_data_dir(data_dir);
        let name: Vec<u16> = mutex_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `name` is valid NUL-terminated UTF-16.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
            .map_err(|e| TrayError::Platform(format!("CreateMutexW failed: {e}")))?;

        // SAFETY: Immediately read thread-local last error from CreateMutexW.
        let last_err = unsafe { GetLastError() };
        if last_err == ERROR_ALREADY_EXISTS {
            // SAFETY: Close the duplicate handle we opened.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Ok(SingleInstanceResult::AlreadyRunning);
        }

        Ok(SingleInstanceResult::Acquired(SingleInstanceGuard {
            handle: handle.0 as isize,
        }))
    }

    pub fn attach_parent_console() {
        #[cfg(not(debug_assertions))]
        {
            // SAFETY: Attaches stdout/stderr to parent console when invoked from a terminal.
            unsafe {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }

    pub fn send_ui_update(proxy: &TrayUiProxy, update: TrayUiUpdate) {
        if !proxy.alive.load(Ordering::Acquire) {
            return;
        }
        let _ = proxy.ui_tx.try_send(update);
        if proxy.alive.load(Ordering::Acquire) {
            // SAFETY: `main_thread_id` is guarded by `alive` and its queue was created via PeekMessageW.
            unsafe {
                let _ = PostThreadMessageW(
                    proxy.main_thread_id,
                    WM_TUMAA_UI_UPDATE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub fn post_quit(proxy: &TrayUiProxy) {
        if proxy.alive.load(Ordering::Acquire) {
            // SAFETY: Posts WM_QUIT to exit the live GetMessageW loop cleanly.
            unsafe {
                let _ = PostThreadMessageW(proxy.main_thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn drain_ui_updates(
        ui_rx: &std_mpsc::Receiver<TrayUiUpdate>,
        pause_item: &MenuItem,
        autostart_item: &CheckMenuItem,
        tray_icon: &TrayIcon,
    ) {
        while let Ok(update) = ui_rx.try_recv() {
            match update {
                TrayUiUpdate::SetPaused(paused) => {
                    let label = if paused {
                        "Resume Tracking"
                    } else {
                        "Pause Tracking"
                    };
                    pause_item.set_text(label);
                }
                TrayUiUpdate::SetAutostart(enabled) => {
                    autostart_item.set_checked(enabled);
                }
                TrayUiUpdate::SetTooltip(text) => {
                    let _ = tray_icon.set_tooltip(Some(text));
                }
            }
        }
    }

    pub fn run_tray_loop<F>(initial_autostart: bool, on_ready: F) -> Result<(), TrayError>
    where
        F: FnOnce(tokio_mpsc::Receiver<TrayAction>, TrayUiProxy),
    {
        let _com = StaComGuard::init()?;

        // Force Win32 message queue creation on this thread before sharing its ID.
        let mut msg = MSG::default();
        // SAFETY: Queries no message; creates the calling thread's message queue if absent.
        unsafe {
            let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE);
        }
        // SAFETY: Always safe to query current thread ID.
        let main_thread_id = unsafe { GetCurrentThreadId() };
        let alive = Arc::new(AtomicBool::new(true));
        let _alive_guard = AliveGuard(alive.clone());

        let (rgba, width, height) = generate_vinyl_icon_rgba();
        let icon = Icon::from_rgba(rgba, width, height)
            .map_err(|e| TrayError::Platform(format!("Icon::from_rgba failed: {e}")))?;

        let open_item = MenuItem::new("Open Dashboard", true, None);
        let pause_item = MenuItem::new("Pause Tracking", true, None);
        let autostart_item =
            CheckMenuItem::new("Launch at Windows Login", true, initial_autostart, None);
        let quit_item = MenuItem::new("Quit TUMAA", true, None);
        let sep1 = PredefinedMenuItem::separator();
        let sep2 = PredefinedMenuItem::separator();

        let open_id = open_item.id().clone();
        let pause_id = pause_item.id().clone();
        let autostart_id = autostart_item.id().clone();
        let quit_id = quit_item.id().clone();

        let menu = Menu::new();
        menu.append(&open_item)
            .and_then(|_| menu.append(&sep1))
            .and_then(|_| menu.append(&pause_item))
            .and_then(|_| menu.append(&autostart_item))
            .and_then(|_| menu.append(&sep2))
            .and_then(|_| menu.append(&quit_item))
            .map_err(|e| TrayError::Platform(format!("build tray menu failed: {e}")))?;

        let tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("TUMAA — Tracking")
            .with_icon(icon)
            .build()
            .map_err(|e| TrayError::Platform(format!("TrayIconBuilder::build failed: {e}")))?;

        let (action_tx, action_rx) = tokio_mpsc::channel(CHANNEL_CAP);
        let (ui_tx, ui_rx) = std_mpsc::sync_channel(CHANNEL_CAP);

        let menu_tx = action_tx.clone();
        let quit_alive = alive.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let action = if event.id == open_id {
                Some(TrayAction::OpenDashboard)
            } else if event.id == pause_id {
                Some(TrayAction::TogglePause)
            } else if event.id == autostart_id {
                Some(TrayAction::ToggleAutostart)
            } else if event.id == quit_id {
                Some(TrayAction::Quit)
            } else {
                None
            };
            if let Some(act) = action {
                let res = menu_tx.try_send(act);
                if matches!(res, Err(tokio_mpsc::error::TrySendError::Closed(_)))
                    && act == TrayAction::Quit
                    && quit_alive.load(Ordering::Acquire)
                {
                    // Runtime already exited/panicked: post WM_QUIT directly so icon never zombies.
                    // SAFETY: Guarded by `quit_alive`.
                    unsafe {
                        let _ = PostThreadMessageW(main_thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }));

        let icon_tx = action_tx;
        let last_click = Mutex::new(None::<Instant>);
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let mut guard = last_click.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                let should_open = guard
                    .is_none_or(|prev| now.saturating_duration_since(prev) >= LEFT_CLICK_DEBOUNCE);
                if should_open {
                    *guard = Some(now);
                    let _ = icon_tx.try_send(TrayAction::OpenDashboard);
                }
            }
        }));

        let proxy = TrayUiProxy {
            ui_tx,
            main_thread_id,
            alive,
        };
        on_ready(action_rx, proxy);

        let mut loop_err = None;
        // SAFETY: Standard Win32 message loop; GetMessageW returns >0 for messages,
        // 0 for WM_QUIT, and -1 on error.
        loop {
            let res = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
            if res.0 == 0 {
                break;
            }
            if res.0 < 0 {
                loop_err = Some(TrayError::Platform("GetMessageW failed".to_string()));
                break;
            }
            if msg.message == WM_TUMAA_UI_UPDATE {
                drain_ui_updates(&ui_rx, &pause_item, &autostart_item, &tray_icon);
            } else {
                // SAFETY: Dispatches message retrieved by GetMessageW on this thread.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                // Drain any updates queued while a modal loop (e.g., TrackPopupMenu) ran.
                drain_ui_updates(&ui_rx, &pause_item, &autostart_item, &tray_icon);
            }
        }

        MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
        TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
        drop(tray_icon);

        if let Some(err) = loop_err {
            Err(err)
        } else {
            Ok(())
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use std::path::Path;
    use tokio::sync::mpsc as tokio_mpsc;

    use super::{SingleInstanceGuard, SingleInstanceResult, TrayAction, TrayError, TrayUiProxy, TrayUiUpdate};

    pub fn acquire_single_instance(_data_dir: &Path) -> Result<SingleInstanceResult, TrayError> {
        Ok(SingleInstanceResult::Acquired(SingleInstanceGuard {}))
    }

    pub fn attach_parent_console() {}

    pub fn send_ui_update(_proxy: &TrayUiProxy, _update: TrayUiUpdate) {}

    pub fn post_quit(_proxy: &TrayUiProxy) {}

    pub fn run_tray_loop<F>(_initial_autostart: bool, _on_ready: F) -> Result<(), TrayError>
    where
        F: FnOnce(tokio_mpsc::Receiver<TrayAction>, TrayUiProxy),
    {
        Err(TrayError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_truncates_tooltip_safely_in_utf16() {
        assert_eq!(format_tooltip(true, Some(("Artist", "Song"))), "TUMAA — Paused");
        assert_eq!(format_tooltip(false, None), "TUMAA — Tracking");
        assert_eq!(
            format_tooltip(false, Some(("New\nJeans", "Att\tention\0\u{202E}"))),
            "TUMAA — NewJeans – Attention"
        );
        assert_eq!(
            format_tooltip(false, Some(("", "Solo Track"))),
            "TUMAA — Solo Track"
        );

        let m1 = mutex_name_for_data_dir(Path::new(r"C:\Data\One"));
        let m2 = mutex_name_for_data_dir(Path::new(r"C:\Data\Two"));
        assert!(m1.starts_with("Local\\TUMAA-SingleInstance-"));
        assert_ne!(m1, m2);

        let long_emoji = "🎵".repeat(100);
        let tip = format_tooltip(false, Some(("Artist", &long_emoji)));
        assert!(tip.encode_utf16().count() <= MAX_TOOLTIP_UTF16_LEN);
        assert!(tip.ends_with('…'));
    }

    #[test]
    fn generates_valid_32x32_rgba_icon() {
        let (rgba, w, h) = generate_vinyl_icon_rgba();
        assert_eq!(w, 32);
        assert_eq!(h, 32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        // Corner pixel should be transparent, center should be opaque.
        assert_eq!(rgba[3], 0);
        let center_alpha = rgba[((16 * 32 + 16) * 4) + 3];
        assert_eq!(center_alpha, 255);
    }
}
