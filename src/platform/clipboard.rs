//! Windows clipboard helper for secrets (TOTP codes, seeds, share codes).
//!
//! Uses the app's HWND as the clipboard owner so `EmptyClipboard` + `SetClipboardData`
//! reliably succeeds on Windows, attaches Microsoft's privacy marker formats so Windows
//! Clipboard History (`Win+V`) and Cloud Clipboard exclude the secret, and returns a
//! SHA-256 digest so a background timer can clear the clipboard only if the exact same
//! secret is still present (without retaining plaintext in memory).

use std::ptr;
use std::time::Duration;

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::core::HSTRING;
use zeroize::Zeroizing;

const CF_UNICODETEXT: u32 = 13;

/// Copies `text` to the Windows clipboard with `owner` as clipboard owner and attaches
/// Microsoft's privacy markers (`CanIncludeInClipboardHistory = 0`,
/// `CanUploadToCloudClipboard = 0`, `ExcludeClipboardContentFromMonitorProcessing = 1`).
/// Returns the SHA-256 digest of `text` on success so callers can later clear only if unchanged.
pub fn copy_secret(owner: Option<HWND>, text: &str) -> Option<[u8; 32]> {
    let digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    let mut wide: Zeroizing<Vec<u16>> = Zeroizing::new(encode_utf16_nul(text));

    unsafe {
        if !open_clipboard_with_retry(owner) {
            return None;
        }
        let ok = (|| -> Option<()> {
            EmptyClipboard().ok()?;

            // Never publish text unless Windows accepted the privacy formats.
            set_dword_marker("ExcludeClipboardContentFromMonitorProcessing", 1)?;
            set_dword_marker("CanIncludeInClipboardHistory", 0)?;
            set_dword_marker("CanUploadToCloudClipboard", 0)?;

            let byte_len = wide.len() * std::mem::size_of::<u16>();
            let text_mem = alloc_hglobal_bytes(std::slice::from_raw_parts(
                wide.as_ptr().cast::<u8>(),
                byte_len,
            ))?;
            if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(text_mem.0))).is_err() {
                let _ = GlobalFree(Some(text_mem));
                return None;
            }

            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        wide.iter_mut().for_each(|u| *u = 0);
        ok.then_some(digest)
    }
}

/// Clears the Windows clipboard only if its current Unicode text still hashes to `expected_hash`.
pub fn clear_if_matches(expected_hash: &[u8; 32]) -> bool {
    unsafe {
        if !open_clipboard_with_retry(None) {
            return false;
        }
        let cleared = (|| -> bool {
            if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
                return false;
            }
            let Ok(handle) = GetClipboardData(CF_UNICODETEXT) else {
                return false;
            };
            let hglobal = HGLOBAL(handle.0);
            let max_u16 = GlobalSize(hglobal) / std::mem::size_of::<u16>();
            if max_u16 == 0 {
                return false;
            }
            let ptr = GlobalLock(hglobal);
            if ptr.is_null() {
                return false;
            }
            let units = std::slice::from_raw_parts(ptr.cast::<u16>(), max_u16);
            let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let current = Zeroizing::new(String::from_utf16_lossy(&units[..len]));
            let _ = GlobalUnlock(hglobal);

            let actual: [u8; 32] = Sha256::digest(current.as_bytes()).into();
            if actual == *expected_hash {
                EmptyClipboard().is_ok()
            } else {
                false
            }
        })();
        let _ = CloseClipboard();
        cleared
    }
}

fn encode_utf16_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn open_clipboard_with_retry(owner: Option<HWND>) -> bool {
    for attempt in 0..5 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return true;
        }
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    false
}

unsafe fn alloc_hglobal_bytes(bytes: &[u8]) -> Option<HGLOBAL> {
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.ok()?;
    let ptr = unsafe { GlobalLock(hglobal) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(hglobal)) };
        return None;
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hglobal);
    }
    Some(hglobal)
}

unsafe fn set_dword_marker(format_name: &str, value: u32) -> Option<()> {
    let name = HSTRING::from(format_name);
    let fmt = unsafe { RegisterClipboardFormatW(&name) };
    if fmt == 0 {
        return None;
    }
    let bytes = value.to_ne_bytes();
    let mem = unsafe { alloc_hglobal_bytes(&bytes) }?;
    if unsafe { SetClipboardData(fmt, Some(HANDLE(mem.0))) }.is_err() {
        let _ = unsafe { GlobalFree(Some(mem)) };
        return None;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_encoding_is_nul_terminated() {
        assert_eq!(encode_utf16_nul("123456"), vec![49, 50, 51, 52, 53, 54, 0]);
        assert_eq!(encode_utf16_nul(""), vec![0]);
    }
}
