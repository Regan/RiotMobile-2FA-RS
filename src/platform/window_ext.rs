//! Native Windows HWND helpers for GPUI windows (topmost, hide/show, exclude-from-capture,
//! screen-space client bounds, and AppUserModelID).

use gpui::{App, Bounds, Context, Pixels, Size, Window, point, px};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HWND_NOTOPMOST,
    HWND_TOPMOST, IsIconic, IsWindowVisible, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindowAsync, WINDOW_DISPLAY_AFFINITY,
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

/// Applies Windows capture exclusion (`WDA_EXCLUDEFROMCAPTURE`) when Streamer mode is
/// enabled so the main window and push prompts stay hidden from OBS, Discord, and screen
/// recorders while remaining visible on the user's display (Windows 10 2004+).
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
    pub fn bounds(cx: &App, size: Size<Pixels>) -> Bounds<Pixels> {
        match cx.primary_display() {
            Some(display) => flyout_bounds(display.visible_bounds(), size),
            None => Bounds::centered(None, size, cx),
        }
    }

    pub fn observe<T: 'static>(
        window: &mut Window,
        cx: &Context<T>,
        dismiss: impl Fn(&mut T, HWND, &mut Context<T>) + 'static,
    ) {
        cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active()
                && let Some(hwnd) = hwnd_from_gpui_window(window)
                && is_shown(hwnd)
                && !app_has_foreground()
            {
                dismiss(view, hwnd, cx);
            }
        })
        .detach();

        // GPUI reports bounds on activation and after Windows moves the window.
        cx.observe_window_bounds(window, |_, window, cx| {
            let Some(hwnd) = hwnd_from_gpui_window(window) else {
                return;
            };
            if !is_shown(hwnd) {
                return;
            }
            let target = Self::bounds(cx, window.viewport_size()).origin;
            // The target display can have a different scale after a monitor change.
            let scale = primary_scale().unwrap_or_else(|| window.scale_factor());
            let x = (f32::from(target.x) * scale).round() as i32;
            let y = (f32::from(target.y) * scale).round() as i32;
            // WM_MOVE re-enters GPUI. Run the move after the current update has returned.
            cx.foreground_executor()
                .spawn(async move {
                    if is_shown(hwnd) {
                        move_client_to(hwnd, x, y);
                    }
                })
                .detach();
        })
        .detach();
    }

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

fn flyout_bounds(work: Bounds<Pixels>, size: Size<Pixels>) -> Bounds<Pixels> {
    let margin = px(12.0);
    let x = (work.right() - size.width - margin).max(work.left());
    let y = (work.bottom() - size.height - margin).max(work.top());
    Bounds::new(point(x, y), size)
}

fn primary_scale() -> Option<f32> {
    let mut dpi_x = 0;
    let mut dpi_y = 0;
    unsafe {
        let primary = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(primary, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).ok()?;
    }
    Some(dpi_x as f32 / 96.0)
}

fn is_shown(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
}

/// A scanner, approval prompt or file picker can take focus within this process.
fn app_has_foreground() -> bool {
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process));
    }
    process == std::process::id()
}

fn move_client_to(hwnd: HWND, x: i32, y: i32) {
    let Some((left, top, _, _)) = client_rect_in_screen_pixels(hwnd) else {
        return;
    };
    if (left, top) == (x, y) {
        return;
    }
    // SetWindowPos positions the outer frame, including any invisible borders.
    let mut frame = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut frame).is_ok() {
            let _ = SetWindowPos(
                hwnd,
                None,
                frame.left + x - left,
                frame.top + y - top,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn flyout_respects_the_work_area_and_clamps_on_small_displays() {
        let window = size(px(420.0), px(520.0));
        let work = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1010.0)));
        let bounds = flyout_bounds(work, window);
        assert_eq!(bounds.right(), px(1908.0));
        assert_eq!(bounds.bottom(), px(998.0));

        let small = Bounds::new(point(px(42.0), px(20.0)), window);
        assert_eq!(flyout_bounds(small, window), small);
    }
}
