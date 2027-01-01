#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    App, Bounds, MenuItem, Point, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, actions,
    prelude::*, px, size,
};
use gpui_platform::application;
use gpui_tray::{Icon, Tray};

use riot_mobile_2fa_rs::core::debug_log;
use riot_mobile_2fa_rs::core::storage::AppStorage;
use riot_mobile_2fa_rs::net::fcm::FcmServiceHandle;
use riot_mobile_2fa_rs::net::riot_api::RiotApiClient;
use riot_mobile_2fa_rs::platform::autostart::is_autostart_enabled;
use riot_mobile_2fa_rs::platform::single_instance::{
    SingleInstanceGuard, activate_existing, default_instance_key,
};
use riot_mobile_2fa_rs::platform::window_ext::set_app_user_model_id;
use riot_mobile_2fa_rs::ui::main_window::{AppCommand, GlobalTray, MainWindow, WindowDependencies};
use riot_mobile_2fa_rs::ui::theme::{MAIN_WIN_H, MAIN_WIN_W, load_embedded_icon_rgba};
use riot_mobile_2fa_rs::version::{APP_NAME, APP_USER_MODEL_ID};

actions!(
    riot_mobile_2fa,
    [
        TrayShow,
        TrayScanQr,
        TrayImportLegacy,
        TraySettings,
        TrayToggleAutostart,
        TrayOpenDebugLog,
        TrayQuit
    ]
);

fn main() {
    set_app_user_model_id(APP_USER_MODEL_ID);

    let force_debug = std::env::args().any(|a| a == "--debug");
    let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "--tray");
    let storage = AppStorage::new_default().expect("failed to resolve %APPDATA%");

    // Single-instance Windows named mutex + Named Pipe wakeup
    let instance_key = default_instance_key();
    let Some(instance_guard) = SingleInstanceGuard::try_acquire(instance_key.clone()) else {
        let _ = activate_existing(&instance_key, Duration::from_secs(5));
        return;
    };

    let debug_enabled = debug_log::init(storage.debug_log_path(), force_debug);
    // Refuse to start writers when the existing vault cannot be read.
    let accounts = match storage.open_vault() {
        Ok(vault) => vault,
        Err(_) => {
            tracing::error!("Account vault could not be opened. Startup cancelled.");
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("Cannot open account vault")
                .set_description(format!(
                    "Your accounts have not been changed. Check your Windows profile and file permissions, or restore a known-good backup.\n\n{}",
                    storage.accounts_path().display(),
                ))
                .show();
            return;
        }
    };

    // Compact background Tokio runtime (2 worker threads for FCM MCS, Riot API, CDP, QR, Updater)
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("riot2fa-io")
        .enable_all()
        .build()
        .expect("failed to start Tokio runtime");
    let rt_handle = runtime.handle().clone();

    let api = RiotApiClient::new().expect("failed to build Riot HTTP client");
    let (fcm_tx, fcm_rx) = async_channel::unbounded();
    let fcm = FcmServiceHandle::start(&rt_handle, storage.clone(), fcm_tx);

    let (cmd_tx, cmd_rx) = async_channel::unbounded::<AppCommand>();

    // Forward single-instance Named Pipe wakeups into the GPUI command channel
    let (wake_tx, wake_rx) = async_channel::bounded::<()>(4);
    instance_guard.spawn_listener(&rt_handle, wake_tx);
    let cmd_tx_wake = cmd_tx.clone();
    rt_handle.spawn(async move {
        while wake_rx.recv().await.is_ok() {
            let _ = cmd_tx_wake.send(AppCommand::ShowMainWindow).await;
        }
    });

    let window_visible = Arc::new(AtomicBool::new(!start_minimized));
    let storage_for_app = storage.clone();
    let fcm_for_app = fcm.clone();

    application().run(move |cx: &mut App| {
        // Keep app alive silently in the system tray when main window hides/closes
        cx.set_quit_mode(QuitMode::Explicit);

        // Wire global tray actions
        let tx_show = cmd_tx.clone();
        cx.on_action(move |_: &TrayShow, _cx| {
            let _ = tx_show.try_send(AppCommand::ShowMainWindow);
        });
        let tx_qr = cmd_tx.clone();
        cx.on_action(move |_: &TrayScanQr, _cx| {
            let _ = tx_qr.try_send(AppCommand::StartQrScan);
        });
        let tx_imp = cmd_tx.clone();
        cx.on_action(move |_: &TrayImportLegacy, _cx| {
            let _ = tx_imp.try_send(AppCommand::OpenImportLegacy);
        });
        let tx_set = cmd_tx.clone();
        cx.on_action(move |_: &TraySettings, _cx| {
            let _ = tx_set.try_send(AppCommand::OpenSettings);
        });
        let tx_auto = cmd_tx.clone();
        cx.on_action(move |_: &TrayToggleAutostart, _cx| {
            let _ = tx_auto.try_send(AppCommand::ToggleAutostart);
        });
        let tx_log = cmd_tx.clone();
        cx.on_action(move |_: &TrayOpenDebugLog, _cx| {
            let _ = tx_log.try_send(AppCommand::OpenDebugLog);
        });
        let tx_quit = cmd_tx.clone();
        cx.on_action(move |_: &TrayQuit, _cx| {
            let _ = tx_quit.try_send(AppCommand::QuitApp);
        });

        // Build native Windows system tray icon (`Shell_NotifyIconW`) and store in GPUI Global
        let tray_opt = build_tray(cx, debug_enabled);
        let start_minimized = start_minimized && tray_opt.is_some();
        window_visible.store(!start_minimized, Ordering::Relaxed);
        cx.set_global(GlobalTray(tray_opt));

        let options = main_window_options(cx, start_minimized);
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                MainWindow::new(
                    WindowDependencies {
                        storage: storage_for_app,
                        accounts,
                        api,
                        runtime: rt_handle,
                        fcm: fcm_for_app,
                        fcm_rx,
                        cmd_rx,
                        window_visible,
                    },
                    window,
                    cx,
                )
            })
        })
        .detach_and_log_err(cx);

        if !start_minimized {
            cx.activate(true);
        }
    });

    // Clean shutdown
    fcm.stop();
    drop(instance_guard);
    runtime.shutdown_timeout(Duration::from_secs(2));
}

fn main_window_options(cx: &App, start_minimized: bool) -> WindowOptions {
    // Fixed-size 420x520 Tray Companion window positioned in DPI-aware GPUI logical coords
    let bounds = if let Some(display) = cx.primary_display() {
        let db = display.bounds();
        let margin = px(16.0);
        let taskbar_clearance = px(56.0);
        let x = (db.right() - px(MAIN_WIN_W) - margin).max(db.left() + margin);
        let y = (db.bottom() - px(MAIN_WIN_H) - taskbar_clearance).max(db.top() + margin);
        Bounds::new(Point::new(x, y), size(px(MAIN_WIN_W), px(MAIN_WIN_H)))
    } else {
        Bounds::centered(None, size(px(MAIN_WIN_W), px(MAIN_WIN_H)), cx)
    };

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        is_resizable: false,
        is_minimizable: true,
        focus: !start_minimized,
        show: !start_minimized,
        ..Default::default()
    }
}

fn build_tray(cx: &mut App, debug_enabled: bool) -> Option<Tray> {
    let (rgba, w, h) = load_embedded_icon_rgba()?;
    let icon = Icon::from_rgba(rgba, w, h).build().ok()?;

    let tray = Tray::builder()
        .icon(icon)
        .tooltip(APP_NAME)
        .on_activate(TrayShow)
        .menu(move |_cx| {
            let autostart_label = if is_autostart_enabled() {
                "✓ Start with Windows"
            } else {
                "Start with Windows"
            };
            let mut items = vec![
                MenuItem::action("Show", TrayShow),
                MenuItem::action("Scan QR Code", TrayScanQr),
                MenuItem::action("Import from Riot2FA…", TrayImportLegacy),
                MenuItem::separator(),
                MenuItem::action(autostart_label, TrayToggleAutostart),
                MenuItem::action("Settings…", TraySettings),
            ];
            if debug_enabled {
                items.push(MenuItem::action("Open debug log", TrayOpenDebugLog));
            }
            items.push(MenuItem::separator());
            items.push(MenuItem::action("Quit", TrayQuit));
            items
        })
        .build(cx)
        .ok()?;
    Some(tray)
}

#[cfg(test)]
mod tests {
    use super::*;
    use riot_mobile_2fa_rs::platform::window_ext::{
        TrayWindow, hide_window, hwnd_from_gpui_window,
    };

    #[test]
    #[ignore = "briefly shows a blank GPUI window on a Windows desktop"]
    fn tray_startup_uses_compact_bounds_on_first_and_later_shows() {
        let (tx, rx) = std::sync::mpsc::channel();
        application().run(move |cx| {
            cx.set_quit_mode(QuitMode::Explicit);
            let options = main_window_options(cx, true);
            let mut tray = TrayWindow::new(!options.show);
            let open = cx.open_window(options, |_, cx| cx.new(|_| gpui::Empty));
            cx.spawn(async move |cx| {
                let handle = open.await.unwrap();
                for show in [true, false, true, false] {
                    cx.update_window(handle.into(), |_, window, _| {
                        if show {
                            tray.show(window);
                        } else {
                            hide_window(hwnd_from_gpui_window(window).unwrap());
                        }
                    })
                    .unwrap();
                    for _ in 0..100 {
                        cx.background_executor()
                            .timer(Duration::from_millis(10))
                            .await;
                        let visible = cx
                            .update_window(handle.into(), |_, w, _| w.is_visible())
                            .unwrap();
                        if visible == show {
                            break;
                        }
                    }
                    let state = cx
                        .update_window(handle.into(), |_, w, _| (w.is_visible(), w.viewport_size()))
                        .unwrap();
                    tx.send(state).unwrap();
                }
                cx.update_window(handle.into(), |_, window, _| window.remove_window())
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let states: Vec<_> = rx.try_iter().collect();
        assert_eq!(states.len(), 4);
        assert!(!states[1].0);
        assert!(!states[3].0);
        for (visible, viewport) in [states[0], states[2]] {
            assert!(visible);
            // Fractional display scaling may round the physical client size.
            assert!((f32::from(viewport.width) - MAIN_WIN_W).abs() <= 1.0);
            assert!((f32::from(viewport.height) - MAIN_WIN_H).abs() <= 1.0);
        }
    }
}
