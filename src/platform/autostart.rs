//! Windows per-user auto-start management via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use std::path::Path;

use anyhow::{Context, Result};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, RRF_RT_REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::HSTRING;

use crate::version::APP_NAME;

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutostartStatus {
    Disabled,
    EnabledCurrent,
    EnabledStale(String),
}

pub fn format_run_command(exe_path: &Path) -> String {
    format!("\"{}\" --minimized", exe_path.display())
}

fn read_run_command() -> Option<String> {
    let subkey = HSTRING::from(RUN_SUBKEY);
    let value_name = HSTRING::from(APP_NAME);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value_name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() || size <= 2 {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    let raw = String::from_utf16_lossy(&buf[..len]);
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn classify_run_command(stored: Option<&str>, current_exe: &Path) -> AutostartStatus {
    let Some(stored) = stored.map(str::trim).filter(|s| !s.is_empty()) else {
        return AutostartStatus::Disabled;
    };
    let expected = format_run_command(current_exe);
    if stored.eq_ignore_ascii_case(&expected) {
        AutostartStatus::EnabledCurrent
    } else {
        AutostartStatus::EnabledStale(stored.to_string())
    }
}

/// Checks whether auto-start is disabled, points to the running executable, or is stale
/// because the executable was moved to a different folder.
pub fn autostart_status() -> AutostartStatus {
    let stored = read_run_command();
    match std::env::current_exe() {
        Ok(exe) => classify_run_command(stored.as_deref(), &exe),
        Err(_) => match stored {
            Some(_) => AutostartStatus::EnabledCurrent,
            None => AutostartStatus::Disabled,
        },
    }
}

/// Returns `true` if `HKCU\...\Run\RiotMobile-2FA-RS` is currently configured.
pub fn is_autostart_enabled() -> bool {
    !matches!(autostart_status(), AutostartStatus::Disabled)
}

/// Enables or disables starting `RiotMobile-2FA-RS` silently in the system tray at Windows logon.
pub fn set_autostart_enabled(enable: bool) -> Result<()> {
    let subkey = HSTRING::from(RUN_SUBKEY);
    let value_name = HSTRING::from(APP_NAME);

    if enable {
        let exe = std::env::current_exe().context("could not resolve current executable path")?;
        let cmd = format_run_command(&exe);
        let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2) };

        let mut hkey = HKEY::default();
        unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &subkey,
                None,
                None,
                Default::default(),
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                None,
                &mut hkey,
                None,
            )
            .ok()
            .context("failed to open HKCU Run registry key")?;
            let set_res = RegSetValueExW(hkey, &value_name, None, REG_SZ, Some(bytes)).ok();
            let _ = RegCloseKey(hkey);
            set_res.context("failed to write auto-start registry value")?;
        }
        tracing::info!("Enabled Windows auto-start");
    } else {
        let mut hkey = HKEY::default();
        let open_res =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, None, KEY_SET_VALUE, &mut hkey) };
        if open_res == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        open_res
            .ok()
            .context("failed to open HKCU Run registry key for removal")?;
        let del_res = unsafe { RegDeleteValueW(hkey, &value_name) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if del_res != ERROR_FILE_NOT_FOUND {
            del_res
                .ok()
                .context("failed to delete auto-start registry value")?;
        }
        tracing::info!("Disabled Windows auto-start");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn quotes_executable_path_with_spaces_and_minimized_flag() {
        let p = PathBuf::from(r"E:\Rust 2FA\target\release\RiotMobile-2FA-RS.exe");
        assert_eq!(
            format_run_command(&p),
            r#""E:\Rust 2FA\target\release\RiotMobile-2FA-RS.exe" --minimized"#
        );
    }

    #[test]
    fn classifies_disabled_current_and_stale_autostart_entries() {
        let current = PathBuf::from(r"C:\Tools\RiotMobile-2FA-RS.exe");
        assert_eq!(
            classify_run_command(None, &current),
            AutostartStatus::Disabled
        );
        assert_eq!(
            classify_run_command(
                Some(r#""c:\tools\riotmobile-2fa-rs.exe" --minimized"#),
                &current
            ),
            AutostartStatus::EnabledCurrent
        );
        assert_eq!(
            classify_run_command(
                Some(r#""C:\OldFolder\RiotMobile-2FA-RS.exe" --minimized"#),
                &current
            ),
            AutostartStatus::EnabledStale(
                r#""C:\OldFolder\RiotMobile-2FA-RS.exe" --minimized"#.into()
            )
        );
    }
}
