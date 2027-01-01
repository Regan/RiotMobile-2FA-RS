use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, KeyDownEvent, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowKind, WindowOptions, div,
    prelude::*, px, size,
};

use crate::platform::screen_capture::{capture_region_luma, decode_qr_from_luma};
use crate::platform::window_ext::{
    client_rect_in_screen_pixels, hwnd_from_gpui_window, set_exclude_from_capture,
    set_window_topmost,
};
use crate::ui::theme;
use crate::ui::tooltip::tooltip;

const HEADER_BAR_HEIGHT: f32 = 30.0;

pub struct QrScannerWindow {
    focus_handle: FocusHandle,
    stop_flag: Arc<AtomicBool>,
    detected: bool,
}

impl QrScannerWindow {
    /// Opens the frameless, transparent, always-on-top QR overlay.
    /// Sends the first decoded QR string on `result_tx` and closes itself automatically.
    pub fn open(
        runtime: tokio::runtime::Handle,
        result_tx: async_channel::Sender<Option<String>>,
        cx: &mut App,
    ) {
        let bounds = Bounds::centered(None, size(px(300.0), px(300.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            window_background: WindowBackgroundAppearance::Transparent,
            kind: WindowKind::Floating,
            is_resizable: true,
            is_minimizable: false,
            focus: true,
            show: true,
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            let hwnd = hwnd_from_gpui_window(window);
            if let Some(h) = hwnd {
                set_window_topmost(h, true);
                set_exclude_from_capture(h, true);
            }
            cx.new(|cx| Self::new(hwnd, runtime, result_tx, window, cx))
        })
        .detach_and_log_err(cx);
    }

    fn new(
        hwnd: Option<windows::Win32::Foundation::HWND>,
        runtime: tokio::runtime::Handle,
        result_tx: async_channel::Sender<Option<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_worker = stop_flag.clone();
        let hwnd_raw = hwnd.map(|h| h.0 as usize);

        cx.spawn_in(window, async move |this, cx| {
            // Brief grace period so user can position the overlay
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;

            while !stop_worker.load(Ordering::Relaxed) {
                let scale = cx.update(|window, _| window.scale_factor()).unwrap_or(1.0);

                let maybe_decoded = if let Some(raw) = hwnd_raw {
                    let stop_inner = stop_worker.clone();
                    runtime
                        .spawn_blocking(move || {
                            if stop_inner.load(Ordering::Relaxed) {
                                return None;
                            }
                            let h = windows::Win32::Foundation::HWND(raw as *mut core::ffi::c_void);
                            let (cx0, cy0, cw, ch) = client_rect_in_screen_pixels(h)?;
                            let bar_px = (HEADER_BAR_HEIGHT * scale).round() as i32;
                            let inset = (4.0 * scale).round() as i32;
                            let rx = cx0 + inset;
                            let ry = cy0 + bar_px + inset;
                            let rw = (cw - 2 * inset).max(16);
                            let rh = (ch - bar_px - 2 * inset).max(16);

                            let luma = capture_region_luma(rx, ry, rw, rh).ok()?;
                            decode_qr_from_luma(&luma, rw as usize, rh as usize)
                        })
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                };

                if let Some(decoded) = maybe_decoded {
                    stop_worker.store(true, Ordering::Relaxed);
                    let _ = this.update_in(cx, |view, _window, cx| {
                        view.detected = true;
                        cx.notify();
                    });
                    let _ = result_tx.try_send(Some(decoded));
                    cx.background_executor()
                        .timer(Duration::from_millis(180))
                        .await;
                    let _ = this.update_in(cx, |_, window, _| {
                        window.remove_window();
                    });
                    return;
                }

                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
            }
        })
        .detach();

        Self {
            focus_handle,
            stop_flag,
            detected: false,
        }
    }

    fn cancel(&mut self, window: &mut Window) {
        self.stop_flag.store(true, Ordering::Relaxed);
        window.remove_window();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.cancel(window);
        }
    }
}

impl Drop for QrScannerWindow {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl Focusable for QrScannerWindow {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for QrScannerWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame_color = if self.detected {
            theme::success()
        } else {
            theme::accent()
        };
        let label_text = if self.detected {
            "QR detected ✓"
        } else {
            "Drag over a QR code…"
        };

        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            // Opaque draggable header bar (drag region kept separate from close button)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(HEADER_BAR_HEIGHT))
                    .bg(theme::title_bg())
                    .border_1()
                    .border_color(frame_color)
                    .rounded_t(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .h_full()
                            .pl(px(10.0))
                            .items_center()
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if self.detected {
                                        theme::success()
                                    } else {
                                        theme::text()
                                    })
                                    .child(label_text),
                            ),
                    )
                    .child(
                        div()
                            .id("qr-close")
                            .tooltip(tooltip("Cancel QR scan"))
                            .mr(px(4.0))
                            .w(px(22.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .bg(theme::danger_bg())
                            .border_1()
                            .border_color(theme::danger_border())
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme::danger())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::danger()).text_color(theme::win_bg()))
                            .on_click(cx.listener(|this, _, window, _| this.cancel(window)))
                            .child("✕"),
                    ),
            )
            // Hollow transparent viewport
            .child(
                div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .bg(theme::scanner_tint())
                    .border_2()
                    .border_t_0()
                    .border_color(frame_color)
                    .rounded_b(px(6.0))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(3.0))
                            .right(px(5.0))
                            .text_xs()
                            .text_color(frame_color)
                            .child("◢"),
                    ),
            )
    }
}
