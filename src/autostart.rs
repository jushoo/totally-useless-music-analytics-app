use std::fmt;
use std::path::Path;

/// Errors returned when reading or updating the Windows login autostart entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutostartError {
    Io(String),
    Registry(String),
    Unsupported,
}

impl fmt::Display for AutostartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "autostart I/O error: {msg}"),
            Self::Registry(msg) => write!(f, "autostart registry error: {msg}"),
            Self::Unsupported => write!(f, "autostart is only supported on Windows"),
        }
    }
}

impl std::error::Error for AutostartError {}

/// Validate an executable path before writing it to the Windows `Run` registry value.
pub fn validate_exe_path(exe_path: &Path) -> Result<(), AutostartError> {
    if !exe_path.is_absolute() {
        return Err(AutostartError::Io(
            "executable path must be absolute".to_string(),
        ));
    }
    let s = exe_path.to_string_lossy();
    if s.is_empty() || s.contains('"') || s.chars().any(char::is_control) {
        return Err(AutostartError::Io(
            "executable path contains invalid characters".to_string(),
        ));
    }
    Ok(())
}

/// Quote an executable path for the Windows `Run` registry value so spaces are preserved.
pub fn format_run_command(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.display())
}

/// Return true if `exe_path` appears to live inside a Cargo `target/debug` directory.
pub fn is_debug_binary_path(exe_path: &Path) -> bool {
    let parts: Vec<String> = exe_path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    parts.windows(2).any(|w| w[0] == "target" && w[1] == "debug")
}

/// Check whether `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TUMAA` is currently set.
pub fn is_enabled() -> Result<bool, AutostartError> {
    platform::is_enabled()
}

/// Create or remove the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TUMAA` entry.
pub fn set_enabled(enabled: bool) -> Result<(), AutostartError> {
    platform::set_enabled(enabled)
}

#[cfg(target_os = "windows")]
mod platform {
    use tracing::warn;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    use super::{AutostartError, format_run_command, is_debug_binary_path, validate_exe_path};

    const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const VALUE_NAME: &str = "TUMAA";
    const MAX_RUN_VALUE_BYTES: u32 = 8192;

    struct RegKeyGuard(HKEY);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: `self.0` was successfully opened or created by Win32 Registry APIs.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open_run_key(
        access: windows::Win32::System::Registry::REG_SAM_FLAGS,
    ) -> Result<Option<RegKeyGuard>, AutostartError> {
        let subkey = to_wide_null(RUN_KEY_PATH);
        let mut hkey = HKEY::default();
        // SAFETY: `subkey` is NUL-terminated UTF-16 and `hkey` receives the opened handle.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                access,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            Ok(None)
        } else if status.is_err() {
            Err(AutostartError::Registry(format!(
                "RegOpenKeyExW failed: {status:?}"
            )))
        } else {
            Ok(Some(RegKeyGuard(hkey)))
        }
    }

    fn create_run_key() -> Result<RegKeyGuard, AutostartError> {
        let subkey = to_wide_null(RUN_KEY_PATH);
        let mut hkey = HKEY::default();
        // SAFETY: `subkey` is NUL-terminated UTF-16; creates or opens HKCU Run key with KEY_SET_VALUE.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if status.is_err() {
            return Err(AutostartError::Registry(format!(
                "RegCreateKeyExW failed: {status:?}"
            )));
        }
        Ok(RegKeyGuard(hkey))
    }

    pub fn is_enabled() -> Result<bool, AutostartError> {
        let Some(key) = open_run_key(KEY_QUERY_VALUE)? else {
            return Ok(false);
        };
        let name = to_wide_null(VALUE_NAME);
        let mut val_type = REG_VALUE_TYPE::default();
        let mut buf_bytes: u32 = 0;
        // SAFETY: Passing NULL for `lpData` queries type and required byte length only.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut buf_bytes),
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status.is_err() {
            return Err(AutostartError::Registry(format!(
                "RegQueryValueExW failed: {status:?}"
            )));
        }
        if val_type != REG_SZ || buf_bytes <= 2 || buf_bytes > MAX_RUN_VALUE_BYTES {
            return Ok(false);
        }

        let u16_len = (buf_bytes as usize).div_ceil(2);
        let mut wide = vec![0u16; u16_len];
        let mut actual_bytes = (wide.len() * 2) as u32;
        // SAFETY: `wide` buffer is writable and sized to match `actual_bytes`.
        let read_status = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut val_type),
                Some(wide.as_mut_ptr() as *mut u8),
                Some(&mut actual_bytes),
            )
        };
        if read_status.is_err() || val_type != REG_SZ {
            return Ok(false);
        }
        let used_u16 = (actual_bytes as usize / 2).min(wide.len());
        let text = String::from_utf16_lossy(&wide[..used_u16]);
        Ok(!text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).is_empty())
    }

    pub fn set_enabled(enabled: bool) -> Result<(), AutostartError> {
        let name = to_wide_null(VALUE_NAME);

        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| AutostartError::Io(format!("current_exe failed: {e}")))?;
            validate_exe_path(&exe)?;
            if is_debug_binary_path(&exe) {
                warn!(
                    exe = %exe.display(),
                    "enabling autostart using a debug build binary; replace with release build when ready"
                );
            }
            let key = create_run_key()?;
            let cmd = format_run_command(&exe);
            let wide = to_wide_null(&cmd);
            // SAFETY: `wide` is a valid NUL-terminated UTF-16 slice whose byte length fits in slice.
            let data = unsafe {
                std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                )
            };
            // SAFETY: `key.0` is opened with `KEY_SET_VALUE`; `name` and `data` remain live for call.
            let status: WIN32_ERROR = unsafe {
                RegSetValueExW(key.0, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(data))
            };
            if status.is_err() {
                return Err(AutostartError::Registry(format!(
                    "RegSetValueExW failed: {status:?}"
                )));
            }
            Ok(())
        } else {
            let Some(key) = open_run_key(KEY_SET_VALUE)? else {
                return Ok(());
            };
            // SAFETY: `key.0` is opened with `KEY_SET_VALUE`; `name` is NUL-terminated UTF-16.
            let status: WIN32_ERROR = unsafe { RegDeleteValueW(key.0, PCWSTR(name.as_ptr())) };
            if status.is_ok() || status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(AutostartError::Registry(format!(
                    "RegDeleteValueW failed: {status:?}"
                )))
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::AutostartError;

    pub fn is_enabled() -> Result<bool, AutostartError> {
        Ok(false)
    }

    pub fn set_enabled(_enabled: bool) -> Result<(), AutostartError> {
        Err(AutostartError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn quotes_exe_path_with_spaces() {
        let p = PathBuf::from(r"C:\Users\My User\Apps\tumaa.exe");
        assert_eq!(format_run_command(&p), r#""C:\Users\My User\Apps\tumaa.exe""#);
    }

    #[test]
    fn detects_debug_binary_paths() {
        assert!(is_debug_binary_path(Path::new(
            r"C:\repo\target\debug\tumaa.exe"
        )));
        assert!(is_debug_binary_path(Path::new(
            "/home/user/repo/target/Debug/tumaa"
        )));
        assert!(!is_debug_binary_path(Path::new(
            r"C:\repo\target\release\tumaa.exe"
        )));
        assert!(!is_debug_binary_path(Path::new(
            r"C:\Program Files\TUMAA\tumaa.exe"
        )));
    }

    #[test]
    fn validates_exe_paths() {
        #[cfg(target_os = "windows")]
        {
            assert!(validate_exe_path(Path::new(r"C:\Apps\tumaa.exe")).is_ok());
            assert!(validate_exe_path(Path::new(r#"C:\Apps\bad"quote.exe"#)).is_err());
            assert!(validate_exe_path(Path::new("C:\\Apps\\bad\0.exe")).is_err());
        }
        assert!(validate_exe_path(Path::new("relative/tumaa.exe")).is_err());
    }
}
