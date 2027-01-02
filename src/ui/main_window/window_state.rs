use std::sync::atomic::Ordering;

use gpui::{Context, Window};
use windows::Win32::Foundation::HWND;

use super::{ActiveModal, AppCommand, AppSettings, GlobalTray, MainWindow, compute_codes};
use crate::platform::notifications::show_toast_notification;
use crate::platform::window_ext::{hide_window, hwnd_from_gpui_window};
use crate::services::accounts::{Accounts, EditError};
use crate::version::APP_NAME;

impl MainWindow {
    pub(super) fn try_edit_accounts<T>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Accounts) -> Result<T, EditError>,
    ) -> Result<T, EditError> {
        let previous = self.accounts.generation();
        let result = edit(&mut self.accounts)?;
        if previous != self.accounts.generation() {
            self.cached_codes = compute_codes(&self.accounts);
            self.pinned_accounts
                .retain(|id| self.accounts.contains_id(*id));
            if !self.accounts.is_empty() {
                self.legacy_banner_count = None;
            }
            cx.notify();
        }
        Ok(result)
    }

    pub(super) fn edit_accounts<T>(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Accounts) -> Result<T, EditError>,
    ) -> Option<T> {
        match self.try_edit_accounts(cx, edit) {
            Ok(result) => Some(result),
            Err(error) => {
                let (title, message) = match error {
                    EditError::Duplicate => ("Already saved", error.to_string()),
                    EditError::Stale => ("Account changed", error.to_string()),
                    EditError::Save(_) => {
                        tracing::error!("Could not save account vault");
                        ("Save failed", "No account changes were saved. Check disk space and file permissions, then try again.".into())
                    }
                };
                self.modal = Some(ActiveModal::Notice {
                    title: title.into(),
                    message,
                    is_warning: true,
                });
                cx.notify();
                None
            }
        }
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

    fn hide_flyout(&mut self, hwnd: HWND, cx: &mut Context<Self>) {
        self.menu_account = None;
        self.hovered_account = None;
        self.pinned_accounts.clear();
        if matches!(
            &self.modal,
            Some(ActiveModal::ViewSeed { .. } | ActiveModal::Share { .. })
        ) || matches!(&self.modal, Some(ActiveModal::Export(s)) if !s.busy)
        {
            self.close_modal(cx);
        }
        self.window_visible.store(false, Ordering::Relaxed);
        hide_window(hwnd);
        cx.notify();
    }

    pub(super) fn dismiss_on_focus_loss(&mut self, hwnd: HWND, cx: &mut Context<Self>) {
        // Browser sign-in and scanning intentionally transfer focus away from the flyout.
        if self.should_keep_open_on_focus_loss() || !has_tray(cx) {
            return;
        }
        // Preserve an import in progress when switching away to copy a code.
        self.hide_flyout(hwnd, cx);
    }

    pub(super) fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = hwnd_from_gpui_window(window).filter(|_| has_tray(cx)) else {
            // With no tray there is no Quit menu and no way to restore a hidden app.
            self.handle_app_command(AppCommand::QuitApp, window, cx);
            return;
        };
        if matches!(self.modal, Some(ActiveModal::Import(_))) {
            self.close_modal(cx);
        }
        if !self.settings.tray_hint_shown {
            let message = if self.update_settings(|s| s.tray_hint_shown = true, cx) {
                "Still running in the system tray."
            } else {
                "Still running in the system tray. Could not save the tray preference."
            };
            show_toast_notification(APP_NAME, message);
        }
        self.hide_flyout(hwnd, cx);
    }

    pub(super) fn restore_from_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_visible.store(true, Ordering::Relaxed);
        self.tray_window.show(window);
        self.on_tick(cx);
    }
}

fn has_tray(cx: &gpui::App) -> bool {
    cx.try_global::<GlobalTray>()
        .is_some_and(|tray| tray.0.is_some())
}
