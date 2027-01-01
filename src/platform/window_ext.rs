//! Native Windows HWND helpers for GPUI windows (topmost, hide/show, exclude-from-capture,
//! screen-space client bounds, and AppUserModelID).

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, HWND_NOTOPMOST, HWND_TOPMOST, SPI_GETWORKAREA, SW_HIDE, SW_RESTORE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindowAsync, SystemParametersInfoW, WINDOW_DISPLAY_AFFINITY,
};
use windows::core::HSTRING;

const WDA_NONE: u32 = 0x0000_0000;
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

pub fn set_app_user_model_id(app_id: &str) {
    let wide = HSTRING::from(app_id);
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(&wide);
    }
}

pub fn hwnd_from_gpui_window(window: &gpui::Window) -> Option<HWND> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(HWND(win32.hwnd.get() as *mut core::ffi::c_void)),
        _ => None,
    }
}

pub fn set_window_topmost(hwnd: HWND, topmost: bool) {
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Makes the QR scanner overlay invisible to Win32 screen capture (`BitBlt`) while remaining
/// fully visible to the user on screen (Windows 10 2004+).
pub fn set_exclude_from_capture(hwnd: HWND, exclude: bool) {
    let flag = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, WINDOW_DISPLAY_AFFINITY(flag));
    }
}

pub fn hide_window(hwnd: HWND) {
    // Use ShowWindowAsync so Win32 never dispatches synchronous WndProc messages while GPUI holds App RefCell.
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
}

pub struct TrayWindow {
    initial_placement_pending: bool,
}

impl TrayWindow {
    pub fn new(start_hidden: bool) -> Self {
        Self {
            initial_placement_pending: start_hidden,
        }
    }

    pub fn show(&mut self, window: &gpui::Window) {
        // GPUI defers the requested bounds of a hidden Windows window until
        // activation. Showing its HWND directly would expose CW_USEDEFAULT.
        if std::mem::take(&mut self.initial_placement_pending) {
            window.activate_window();
        } else if let Some(hwnd) = hwnd_from_gpui_window(window) {
            // After initial placement, reveal the existing window where the user left it.
            show_and_focus_window(hwnd);
        }
    }
}

fn show_and_focus_window(hwnd: HWND) {
    let raw = hwnd.0 as usize;
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        let _ = ShowWindowAsync(hwnd, SW_SHOW);
    }
    // Defer SetForegroundWindow off the current GPUI borrow stack so WM_ACTIVATE/WM_SETFOCUS never re-enters.
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        unsafe {
            let h = HWND(raw as *mut core::ffi::c_void);
            let _ = SetForegroundWindow(h);
        }
    });
}

/// Returns `(left, top, width, height)` of the window's client area in physical screen pixels.
pub fn client_rect_in_screen_pixels(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    unsafe {
        let mut rc = RECT::default();
        GetClientRect(hwnd, &mut rc).ok()?;
        let mut tl = POINT {
            x: rc.left,
            y: rc.top,
        };
        let mut br = POINT {
            x: rc.right,
            y: rc.bottom,
        };
        if !ClientToScreen(hwnd, &mut tl).as_bool() || !ClientToScreen(hwnd, &mut br).as_bool() {
            return None;
        }
        Some((tl.x, tl.y, br.x - tl.x, br.y - tl.y))
    }
}

/// Returns primary monitor work-area bottom-right coordinates suitable for placing a tray flyout.
pub fn tray_flyout_origin(window_w: f32, window_h: f32) -> Option<(f32, f32)> {
    unsafe {
        let mut rc = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rc as *mut RECT).cast()),
            Default::default(),
        )
        .ok()?;
        let margin = 12.0;
        let x = (rc.right as f32 - window_w - margin).max(rc.left as f32 + margin);
        let y = (rc.bottom as f32 - window_h - margin).max(rc.top as f32 + margin);
        Some((x, y))
    }
}
