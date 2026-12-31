use std::sync::atomic::Ordering;

use gpui::{Context, Window};

use super::{Account, ActiveModal, AppCommand, AppSettings, GlobalTray, MainWindow, compute_codes};
use crate::platform::notifications::show_toast_notification;
use crate::platform::window_ext::{hide_window, hwnd_from_gpui_window, show_and_focus_window};
use crate::version::APP_NAME;

impl MainWindow {
    #[must_use]
    pub(super) fn persist_accounts(&mut self, next: Vec<Account>, cx: &mut Context<Self>) -> bool {
        if self.accounts.replace(next).is_err() {
            tracing::error!("Could not save account vault");
            self.modal = Some(ActiveModal::Notice {
                title: "Save failed".into(),
                message: "No account changes were saved. Check disk space and file permissions, then try again.".into(),
                is_warning: true,
            });
            cx.notify();
            return false;
        }
        self.cached_codes = compute_codes(&self.accounts);
        if !self.accounts.is_empty() {
            self.legacy_banner_count = None;
        }
        true
    }

    #[must_use]
    pub(super) fn update_settings(
        &mut self,
        edit: impl FnOnce(&mut AppSettings),
        cx: &mut Context<Self>,
    ) -> bool {
        match self.storage.update_settings(edit) {
            Ok(settings) => {
                self.settings = settings;
                true
            }
            Err(_) => {
                tracing::warn!("Could not save settings");
                self.show_toast("Could not save settings. Existing file unchanged.", cx);
                false
            }
        }
    }

    pub(super) fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu_seed = None;
        self.hovered_code_seed = None;
        self.pinned_code_seeds.clear();
        if matches!(
            self.modal,
            Some(ActiveModal::Import(_) | ActiveModal::ViewSeed { .. } | ActiveModal::Share { .. })
        ) {
            self.close_modal(cx);
        }
        cx.notify();

        let hwnd = hwnd_from_gpui_window(window).filter(|_| {
            cx.try_global::<GlobalTray>()
                .is_some_and(|tray| tray.0.is_some())
        });
        let Some(hwnd) = hwnd else {
            // With no tray there is no Quit menu and no way to restore a hidden app.
            self.handle_app_command(AppCommand::QuitApp, window, cx);
            return;
        };
        if !self.settings.tray_hint_shown {
            let message = if self.update_settings(|s| s.tray_hint_shown = true, cx) {
                "Still running in the system tray."
            } else {
                "Still running in the system tray. Could not save the tray preference."
            };
            show_toast_notification(APP_NAME, message);
        }
        self.window_visible.store(false, Ordering::Relaxed);
        hide_window(hwnd);
    }

    pub(super) fn restore_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_visible.store(true, Ordering::Relaxed);
        if let Some(hwnd) = hwnd_from_gpui_window(window) {
            show_and_focus_window(hwnd);
        }
        self.on_tick(cx);
    }
}
