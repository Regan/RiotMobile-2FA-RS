#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    App, MenuItem, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, actions, prelude::*, px,
    size,
};
use gpui_platform::application;
use gpui_tray::{Icon, Tray};

use riot_mobile_2fa_rs::core::debug_log;
use riot_mobile_2fa_rs::core::storage::AppStorage;
use riot_mobile_2fa_rs::net::fcm::FcmServiceHandle;
use riot_mobile_2fa_rs::net::login_cdp::cleanup_stale_login_profiles;
use riot_mobile_2fa_rs::net::riot_api::RiotApiClient;
use riot_mobile_2fa_rs::net::updater::{cleanup_old_binaries, wait_for_parent_exit_from_args};
use riot_mobile_2fa_rs::platform::autostart::is_autostart_enabled;
use riot_mobile_2fa_rs::platform::single_instance::{
    InstanceMessage, SingleInstanceGuard, activate_existing, default_instance_key, quit_and_wait,
};
use riot_mobile_2fa_rs::platform::window_ext::{TrayWindow, set_app_user_model_id};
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
    riot_mobile_2fa_rs::net::ensure_tls_provider();
    set_app_user_model_id(APP_USER_MODEL_ID);
    wait_for_parent_exit_from_args();

    let force_debug = std::env::args().any(|a| a == "--debug");
    let start_minimized = std::env::args().any(|a| a == "--minimized" || a == "--tray");
    let request_quit = std::env::args().any(|a| a == "--quit");

    // Single-instance Windows named mutex + Named Pipe IPC
    let instance_key = default_instance_key();
    if request_quit {
        if !quit_and_wait(&instance_key, Duration::from_secs(5)) {
            std::process::exit(1);
        }
        return;
    }
    let storage = AppStorage::new_default().expect("failed to resolve %APPDATA%");
    let Some(instance_guard) = SingleInstanceGuard::try_acquire(instance_key.clone()) else {
        let _ = activate_existing(&instance_key, Duration::from_secs(5));
        return;
    };

    cleanup_old_binaries();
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
    rt_handle.spawn_blocking(cleanup_stale_login_profiles);

    let api = RiotApiClient::new().expect("failed to build Riot HTTP client");
    let (fcm_tx, fcm_rx) = async_channel::unbounded();
    let fcm = FcmServiceHandle::start(&rt_handle, storage.clone(), fcm_tx);

    let (cmd_tx, cmd_rx) = async_channel::unbounded::<AppCommand>();

    // Forward single-instance Named Pipe messages into the GPUI command channel
    let (wake_tx, wake_rx) = async_channel::bounded::<InstanceMessage>(4);
    instance_guard.spawn_listener(&rt_handle, wake_tx);
    let cmd_tx_wake = cmd_tx.clone();
    rt_handle.spawn(async move {
        while let Ok(msg) = wake_rx.recv().await {
            let cmd = match msg {
                InstanceMessage::Show => AppCommand::ShowMainWindow,
                InstanceMessage::Quit => AppCommand::QuitApp,
            };
            let _ = cmd_tx_wake.send(cmd).await;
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
    let bounds = TrayWindow::bounds(cx, size(px(MAIN_WIN_W), px(MAIN_WIN_H)));
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        is_movable: false,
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
    use riot_mobile_2fa_rs::platform::window_ext::{hide_window, hwnd_from_gpui_window};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        SetForegroundWindow, SetWindowPos,
    };

    #[test]
    #[ignore = "briefly shows a blank GPUI window on a Windows desktop"]
    fn tray_startup_uses_compact_bounds_on_first_and_later_shows() {
        let (tx, rx) = std::sync::mpsc::channel();
        let previous = unsafe { GetForegroundWindow() };
        application().run(move |cx| {
            cx.set_quit_mode(QuitMode::Explicit);
            let options = main_window_options(cx, true);
            assert!(!options.is_movable);
            let work = cx.primary_display().unwrap().visible_bounds();
            let mut tray = TrayWindow::new(!options.show);
            let open = cx.open_window(options, |window, cx| {
                cx.new(|cx| {
                    TrayWindow::observe(window, cx, |_, hwnd, _| hide_window(hwnd));
                    gpui::Empty
                })
            });
            cx.spawn(async move |cx| {
                let handle = open.await.unwrap();
                let hwnd = cx
                    .update_window(handle.into(), |_, w, _| hwnd_from_gpui_window(w).unwrap())
                    .unwrap();
                #[derive(Debug)]
                enum Step {
                    Show,
                    SwitchAway,
                    MoveAndShow,
                    Minimize,
                    Close,
                }
                use Step::*;
                for step in [Show, SwitchAway, MoveAndShow, Minimize, Show, Close] {
                    if matches!(step, MoveAndShow) {
                        // Simulate Windows moving the hidden window between tray activations.
                        unsafe {
                            SetWindowPos(
                                hwnd,
                                None,
                                25,
                                25,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                            )
                            .unwrap();
                        }
                    }
                    match step {
                        Show | MoveAndShow => cx
                            .update_window(handle.into(), |_, w, _| tray.show(w))
                            .unwrap(),
                        SwitchAway => unsafe {
                            let _ = SetForegroundWindow(previous);
                        },
                        Minimize => cx
                            .update_window(handle.into(), |_, w, _| w.minimize_window())
                            .unwrap(),
                        Close => hide_window(hwnd),
                    }
                    let mut ready = false;
                    for _ in 0..100 {
                        cx.background_executor()
                            .timer(Duration::from_millis(10))
                            .await;
                        ready = cx
                            .update_window(handle.into(), |_, w, _| match step {
                                Show | MoveAndShow => {
                                    w.is_window_active()
                                        && w.is_visible()
                                        && near_tray(w.bounds(), work)
                                }
                                Minimize => {
                                    !w.is_visible()
                                        && unsafe {
                                            IsIconic(hwnd).as_bool()
                                                && IsWindowVisible(hwnd).as_bool()
                                        }
                                }
                                SwitchAway | Close => {
                                    !w.is_visible() && !unsafe { IsWindowVisible(hwnd).as_bool() }
                                }
                            })
                            .unwrap();
                        if ready {
                            break;
                        }
                    }
                    let bounds = cx
                        .update_window(handle.into(), |_, w, _| w.bounds())
                        .unwrap();
                    tx.send((step, ready, bounds)).unwrap();
                }
                cx.update_window(handle.into(), |_, window, _| window.remove_window())
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let states: Vec<_> = rx.try_iter().collect();
        assert_eq!(states.len(), 6);
        for (step, ready, bounds) in states {
            assert!(ready, "tray step {step:?} timed out at {bounds:?}");
        }
    }

    fn near_tray(actual: gpui::Bounds<gpui::Pixels>, work: gpui::Bounds<gpui::Pixels>) -> bool {
        // Allow one logical pixel for fractional display scaling.
        (actual.size.width - px(MAIN_WIN_W)).abs() <= px(1.0)
            && (actual.size.height - px(MAIN_WIN_H)).abs() <= px(1.0)
            && (work.right() - actual.right() - px(12.0)).abs() <= px(1.0)
            && (work.bottom() - actual.bottom() - px(12.0)).abs() <= px(1.0)
    }
}
