use std::sync::atomic::Ordering;
use std::time::Duration;

use gpui::{Context, Focusable, Window, prelude::*};
use zeroize::Zeroizing;

use super::{AccountKey, ActiveModal, MainWindow};
use crate::core::backup::{self, BACKUP_EXTENSION, MIN_PASSPHRASE_CHARS, default_backup_filename};
use crate::core::legacy_import::is_legacy_python_app_running;
use crate::core::share::export_account_with_options;
use crate::platform::clipboard;
use crate::ui::modals::{ExportModalState, ExportTab};
use crate::ui::text_input::TextInput;

const CLIPBOARD_CLEAR_SECS: u64 = 30;

impl MainWindow {
    /// Copies a secret (TOTP code, seed, share code) using Windows privacy clipboard markers
    /// and schedules an automatic hash-verified clear when `auto_clear_clipboard` is enabled.
    pub fn copy_secret_text(
        &mut self,
        text: &str,
        toast: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(digest) = clipboard::copy_secret(self.main_hwnd, text) else {
            self.show_toast("Could not copy privately. Try again.", cx);
            return false;
        };
        if self.settings.auto_clear_clipboard {
            self.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(CLIPBOARD_CLEAR_SECS)).await;
                let _ =
                    tokio::task::spawn_blocking(move || clipboard::clear_if_matches(&digest)).await;
            });
        }
        if let Some(msg) = toast {
            self.show_toast(msg, cx);
        }
        true
    }

    pub(super) fn secret_copy_handler(
        cx: &Context<Self>,
    ) -> impl Fn(&str, &mut gpui::App) -> bool + use<> {
        let owner = cx.entity().downgrade();
        move |text, cx| {
            owner
                .update(cx, |view, cx| view.copy_secret_text(text, None, cx))
                .unwrap_or(false)
        }
    }

    pub fn open_export_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.is_empty() {
            self.show_toast("No accounts to export", cx);
            return;
        }
        self.menu_account = None;
        let weak_submit = cx.entity().downgrade();
        let copy_pass = Self::secret_copy_handler(cx);
        let copy_confirm = Self::secret_copy_handler(cx);
        let passphrase_input = cx.new(|cx| {
            let weak = weak_submit.clone();
            TextInput::new("Passphrase (8+ characters)", cx)
                .with_secret_copy(copy_pass)
                .masked()
                .with_on_submit(move |_, win, cx| {
                    let weak = weak.clone();
                    win.defer(cx, move |win, cx| {
                        let _ = weak.update(cx, |this, cx| this.submit_encrypted_export(win, cx));
                    });
                })
        });
        let confirm_input = cx.new(|cx| {
            TextInput::new("Confirm passphrase", cx)
                .with_secret_copy(copy_confirm)
                .masked()
                .with_on_submit(move |_, win, cx| {
                    let weak = weak_submit.clone();
                    win.defer(cx, move |win, cx| {
                        let _ = weak.update(cx, |this, cx| this.submit_encrypted_export(win, cx));
                    });
                })
        });
        let focus = passphrase_input.focus_handle(cx);
        let state = ExportModalState {
            tab: ExportTab::Encrypted,
            passphrase_input,
            confirm_input,
            include_sessions: false,
            include_fcm: false,
            busy: false,
            error: None,
        };
        self.modal = Some(ActiveModal::Export(Box::new(state)));
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn switch_export_tab(
        &mut self,
        tab: ExportTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut focus_target = None;
        if let Some(ActiveModal::Export(state)) = self.modal.as_mut() {
            if state.busy {
                return;
            }
            state.tab = tab;
            state.error = None;
            if tab == ExportTab::Encrypted {
                focus_target = Some(state.passphrase_input.focus_handle(cx));
            }
        }
        if let Some(fh) = focus_target {
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    pub fn toggle_export_include_sessions(&mut self, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Export(state)) = self.modal.as_mut()
            && !state.busy
        {
            state.include_sessions = !state.include_sessions;
            cx.notify();
        }
    }

    pub fn toggle_export_include_fcm(&mut self, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Export(state)) = self.modal.as_mut()
            && !state.busy
        {
            state.include_fcm = !state.include_fcm;
            cx.notify();
        }
    }

    pub fn submit_encrypted_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_dialog_busy {
            return;
        }
        let (pass, confirm, include_sessions) = match &self.modal {
            Some(ActiveModal::Export(state)) if !state.busy => (
                Zeroizing::new(state.passphrase_input.read(cx).value().to_string()),
                Zeroizing::new(state.confirm_input.read(cx).value().to_string()),
                state.include_sessions,
            ),
            _ => return,
        };

        if pass.chars().count() < MIN_PASSPHRASE_CHARS {
            if let Some(ActiveModal::Export(state)) = self.modal.as_mut() {
                state.error = Some(format!(
                    "Passphrase must be at least {MIN_PASSPHRASE_CHARS} characters."
                ));
            }
            cx.notify();
            return;
        }
        if *pass != *confirm {
            if let Some(ActiveModal::Export(state)) = self.modal.as_mut() {
                state.error = Some("Passphrases do not match.".to_string());
            }
            cx.notify();
            return;
        }

        if let Some(ActiveModal::Export(state)) = self.modal.as_mut() {
            state.error = None;
        }
        self.file_dialog_busy = true;
        cx.notify();

        let default_name = default_backup_filename();
        cx.spawn_in(window, async move |this, cx| {
            let picked = rfd::AsyncFileDialog::new()
                .set_title("Save encrypted vault backup")
                .set_file_name(default_name)
                .add_filter("Riot2FA Encrypted Backup", &[BACKUP_EXTENSION])
                .save_file()
                .await
                .map(|h| h.path().to_path_buf());

            let prepared = this
                .update_in(cx, |view, window, cx| {
                    view.file_dialog_busy = false;
                    window.activate_window();
                    let path = picked?;
                    if let Some(ActiveModal::Export(state)) = view.modal.as_mut() {
                        state.busy = true;
                        state.error = None;
                    } else {
                        return None;
                    }
                    cx.notify();
                    Some((path, view.accounts.to_vec(), view.runtime.clone()))
                })
                .ok()
                .flatten();

            let Some((path, accounts, rt)) = prepared else {
                return;
            };
            let count = accounts.len();
            let result = rt
                .spawn_blocking(move || {
                    backup::write_encrypted_backup(&path, &accounts, &pass, include_sessions)
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                let in_export = matches!(view.modal, Some(ActiveModal::Export(_)));
                match result {
                    Ok(Ok(())) => {
                        if in_export {
                            view.modal = None;
                        }
                        let scope = if include_sessions {
                            "seeds + sessions"
                        } else {
                            "seeds only"
                        };
                        view.show_toast(
                            format!("Encrypted backup saved ({count} accounts, {scope})"),
                            cx,
                        );
                    }
                    Ok(Err(err)) => {
                        if let Some(ActiveModal::Export(state)) = view.modal.as_mut() {
                            state.busy = false;
                            state.error = Some(err.to_string());
                            cx.notify();
                        } else {
                            view.warn("Backup Export Failed", err.to_string(), cx);
                        }
                    }
                    Err(_) => {
                        if let Some(ActiveModal::Export(state)) = view.modal.as_mut() {
                            state.busy = false;
                            state.error = Some("Export task failed unexpectedly.".to_string());
                            cx.notify();
                        } else {
                            view.warn(
                                "Backup Export Failed",
                                "Export task failed unexpectedly.",
                                cx,
                            );
                        }
                    }
                }
            });
        })
        .detach();
    }

    pub fn submit_riot2fa_json_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_dialog_busy {
            return;
        }
        let include_fcm = match &self.modal {
            Some(ActiveModal::Export(state)) if !state.busy => state.include_fcm,
            _ => return,
        };

        self.file_dialog_busy = true;
        let rt = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut picked = rfd::AsyncFileDialog::new()
                .set_title("Choose an empty folder for Riot2FA JSON export")
                .pick_folder()
                .await
                .map(|h| h.path().to_path_buf());
            let existing = if let Some(dir) = picked.clone() {
                match rt
                    .spawn_blocking(move || backup::existing_json_files(&dir, include_fcm))
                    .await
                {
                    Ok(res) => res.map(Some),
                    Err(_) => Err(anyhow::anyhow!("Folder check task failed.")),
                }
            } else {
                Ok(None)
            };
            if let (Some(dir), Ok(Some(files))) = (&picked, &existing)
                && !files.is_empty()
                && rfd::AsyncMessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("Replace existing Riot2FA files?")
                    .set_description(format!(
                        "Replace {} in {}? Accounts in those files will not be merged. Choose No to keep them.",
                        files.join(", "),
                        dir.display()
                    ))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    .await
                    != rfd::MessageDialogResult::Yes
            {
                picked = None;
            }

            let prepared = this
                .update_in(cx, |view, window, cx| {
                    view.file_dialog_busy = false;
                    window.activate_window();
                    let target_dir = picked?;
                    let Some(ActiveModal::Export(state)) = view.modal.as_mut() else {
                        return None;
                    };
                    let confirmed = match existing {
                        Ok(Some(files)) => files,
                        Ok(None) => return None,
                        Err(err) => {
                            state.error = Some(err.to_string());
                            cx.notify();
                            return None;
                        }
                    };

                    let fcm_bundle = if include_fcm {
                        match view.storage.load_fcm_credentials() {
                            Ok((_, Some(creds))) => {
                                let Ok(pids) = view.storage.load_persistent_ids() else {
                                    state.error = Some(
                                        "Could not read push history. No files were changed."
                                            .into(),
                                    );
                                    cx.notify();
                                    return None;
                                };
                                Some((creds, pids))
                            }
                            Ok((_, None)) | Err(_) => {
                                state.error =
                                    Some("Could not read encrypted push credentials.".into());
                                cx.notify();
                                return None;
                            }
                        }
                    } else {
                        None
                    };

                    state.busy = true;
                    state.error = None;
                    cx.notify();
                    Some((target_dir, view.accounts.to_vec(), fcm_bundle, confirmed))
                })
                .ok()
                .flatten();

            let Some((target_dir, accounts, fcm_bundle, confirmed)) = prepared else {
                return;
            };

            let export_res = rt
                .spawn_blocking(move || {
                    let fcm_ref = fcm_bundle
                        .as_ref()
                        .map(|(creds, pids)| (creds, pids.as_slice()));
                    let summary =
                        backup::export_riot2fa_confirmed(&target_dir, &accounts, fcm_ref, &confirmed)?;
                    let legacy_running = is_legacy_python_app_running();
                    Ok::<_, anyhow::Error>((summary, legacy_running))
                })
                .await;

            let _ = this.update(cx, |view, cx| match export_res {
                Ok(Ok((summary, legacy_running))) => {
                    let mut lines = vec![format!(
                        "Exported {} account(s) to {}",
                        summary.account_count,
                        summary.accounts_path.display()
                    )];
                    let has_cleanup_warning = summary.cleanup_warning.is_some();
                    if let Some(warn) = summary.cleanup_warning {
                        lines.push(warn);
                    }
                    if summary.exported_fcm {
                        lines.push(
                            "Also exported fcm_credentials.json and fcm_persistent_ids.json. Quit RiotMobile-2FA-RS before launching Riot2FA so both apps do not share one push connection."
                                .into(),
                        );
                    }
                    if legacy_running {
                        lines.push(
                            "Riot2FA appears to be running right now — restart it after closing this app to reload the exported files."
                                .into(),
                        );
                    }
                    lines.push(
                        "Remember to delete unencrypted JSON exports once you finish moving your accounts."
                            .into(),
                    );
                    view.modal = Some(ActiveModal::Notice {
                        title: "Riot2FA JSON Exported".into(),
                        message: lines.join("\n\n"),
                        is_warning: summary.exported_fcm || legacy_running || has_cleanup_warning,
                    });
                    cx.notify();
                }
                Ok(Err(err)) => {
                    if let Some(ActiveModal::Export(state)) = view.modal.as_mut() {
                        state.busy = false;
                        state.error = Some(format!("Export failed: {err}"));
                        cx.notify();
                    } else {
                        view.warn("Riot2FA Export Failed", err.to_string(), cx);
                    }
                }
                Err(_) => {
                    if let Some(ActiveModal::Export(state)) = view.modal.as_mut() {
                        state.busy = false;
                        state.error = Some("Export task failed unexpectedly.".into());
                        cx.notify();
                    } else {
                        view.warn(
                            "Riot2FA Export Failed",
                            "Export task failed unexpectedly.",
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn open_rename_modal(
        &mut self,
        key: AccountKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_account = None;
        let Some(account) = self.accounts.lookup(key) else {
            return;
        };
        let current_name = account.name.clone();
        let weak = cx.entity().downgrade();
        let input = cx.new(|cx| {
            let mut field =
                TextInput::new("Riot Name#TAG", cx).with_on_submit(move |_, win, cx| {
                    let weak = weak.clone();
                    win.defer(cx, move |_, cx| {
                        let _ = weak.update(cx, |this, cx| this.submit_rename_account(cx));
                    });
                });
            field.set_value(&current_name, cx);
            field.select_all(cx);
            field
        });
        let focus = input.focus_handle(cx);
        self.modal = Some(ActiveModal::Rename {
            key,
            input,
            error: None,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn submit_rename_account(&mut self, cx: &mut Context<Self>) {
        let (key, new_name) = match &self.modal {
            Some(ActiveModal::Rename { key, input, .. }) => {
                (*key, input.read(cx).value().trim().to_string())
            }
            _ => return,
        };
        if new_name.is_empty() {
            if let Some(ActiveModal::Rename { error, .. }) = self.modal.as_mut() {
                *error = Some("Account name cannot be empty.".into());
            }
            cx.notify();
            return;
        }
        let updated = self.edit_accounts(cx, |book| {
            let mut snap = book.snapshot(key)?;
            snap.account.name = new_name.clone();
            book.update(snap)
        });
        if updated.is_some() {
            self.modal = None;
            self.show_toast(format!("Renamed to {new_name}"), cx);
        }
    }

    pub fn toggle_share_include_session(&mut self, cx: &mut Context<Self>) {
        let Some(ActiveModal::Share {
            key,
            include_session,
            ..
        }) = self.modal
        else {
            return;
        };
        let next = !include_session;
        let Some(account) = self.accounts.lookup(key) else {
            self.close_modal(cx);
            return;
        };
        match export_account_with_options(account, next) {
            Ok(code) => {
                if let Some(ActiveModal::Share {
                    code: active_code,
                    include_session: flag,
                    copied,
                    ..
                }) = self.modal.as_mut()
                {
                    *active_code = code;
                    *flag = next;
                    *copied = false;
                }
                cx.notify();
            }
            Err(err) => {
                self.warn("Share Failed", err.to_string(), cx);
            }
        }
    }

    pub(super) fn should_keep_open_on_focus_loss(&self) -> bool {
        self.login.busy()
            || self.qr_busy
            || self.file_dialog_busy
            || self.modal_is_busy()
            || !self.window_visible.load(Ordering::Relaxed)
    }
}
