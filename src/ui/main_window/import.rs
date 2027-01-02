use gpui::{Context, Focusable, Window, prelude::*, px};
use std::path::PathBuf;
use zeroize::Zeroizing;

use super::{Account, ActiveModal, ImportTab, MainWindow, TextInput};
use crate::core::auth_totp::{decode_seed, extract_seed, normalize_seed};
use crate::core::backup;
use crate::core::legacy_import::{
    ImportAction, ImportMatchKind, default_legacy_dir, inspect_legacy_source, plan_import,
};
use crate::core::share::import_account;
use crate::services::import::migrate;
use crate::ui::modals::ImportModalState;

impl MainWindow {
    pub fn open_import_modal(
        &mut self,
        tab: ImportTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.login.busy() {
            self.show_toast("Finish browser sign-in before importing accounts.", cx);
            return;
        }
        self.menu_account = None;
        let weak = cx.entity().downgrade();
        let copy_pass = Self::secret_copy_handler(cx);
        let copy_share = Self::secret_copy_handler(cx);
        let copy_seed = Self::secret_copy_handler(cx);
        let backup_passphrase_input = cx.new(|cx| {
            TextInput::new("Enter backup passphrase", cx)
                .with_secret_copy(copy_pass)
                .masked()
                .with_on_submit(move |_, win, cx| {
                    let weak = weak.clone();
                    win.defer(cx, move |win, cx| {
                        let _ = weak.update(cx, |this, cx| this.unlock_encrypted_backup(win, cx));
                    });
                })
        });
        let share_code_input = cx.new(|cx| {
            TextInput::new("RIOT2FA1-...", cx)
                .with_secret_copy(copy_share)
                .multiline(px(96.0))
        });
        let manual_name_input = cx.new(|cx| TextInput::new("Riot Name#TAG", cx));
        let manual_seed_input = cx.new(|cx| {
            TextInput::new("JBSWY3DP... or otpauth://...", cx).with_secret_copy(copy_seed)
        });

        let default_dir = default_legacy_dir();
        let mut state = ImportModalState {
            backup_passphrase_input,
            share_code_input,
            manual_name_input,
            manual_seed_input,
            tab,
            source_path: default_dir.clone(),
            encrypted_backup_path: None,
            unlocking_backup: false,
            backup_unlocked: false,
            inspection: None,
            legacy_error: None,
            generation: self.accounts.generation(),
            plan_rows: Vec::new(),
            migrate_fcm: false,
            status_error: None,
        };

        if let Some(dir) = default_dir {
            self.populate_legacy_preview(&mut state, dir, window, cx);
        } else {
            state.legacy_error = Some(
                "APPDATA path unavailable. Click Browse… to select an encrypted backup (.r2fabak) or accounts.json."
                    .to_string(),
            );
        }

        self.modal = Some(ActiveModal::Import(Box::new(state)));
        cx.notify();
    }

    fn populate_legacy_preview(
        &self,
        state: &mut ImportModalState,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        state.source_path = Some(path.clone());
        state.status_error = None;
        if backup::is_encrypted_backup_file(&path) {
            state.encrypted_backup_path = Some(path);
            state.unlocking_backup = false;
            state.backup_unlocked = false;
            state.inspection = None;
            state.plan_rows.clear();
            state.migrate_fcm = false;
            state.legacy_error = None;
            state
                .backup_passphrase_input
                .update(cx, |input, cx| input.clear(cx));
            let fh = state.backup_passphrase_input.focus_handle(cx);
            window.focus(&fh, cx);
            return;
        }

        state.encrypted_backup_path = None;
        state.unlocking_backup = false;
        state.backup_unlocked = false;
        match inspect_legacy_source(&path) {
            Ok(inspection) => {
                state.generation = self.accounts.generation();
                state.plan_rows = plan_import(&self.accounts, &inspection.accounts);
                // Safe default: auto-check FCM migration only when vault has no existing accounts yet
                state.migrate_fcm =
                    inspection.fcm_credentials.is_some() && !self.has_existing_fcm_creds();
                state.inspection = Some(inspection);
                state.legacy_error = None;
            }
            Err(err) => {
                state.inspection = None;
                state.plan_rows.clear();
                state.migrate_fcm = false;
                state.legacy_error = Some(format!(
                    "No Riot2FA data found here ({err}). Click Browse… to choose an encrypted backup (.r2fabak) or accounts.json."
                ));
            }
        }
    }

    pub fn unlock_encrypted_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (path, pass) = match &self.modal {
            Some(ActiveModal::Import(state)) if !state.unlocking_backup => {
                let Some(path) = state.encrypted_backup_path.clone() else {
                    return;
                };
                let pass =
                    Zeroizing::new(state.backup_passphrase_input.read(cx).value().to_string());
                (path, pass)
            }
            _ => return,
        };

        if pass.is_empty() {
            if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                state.status_error = Some("Enter the backup passphrase.".into());
            }
            cx.notify();
            return;
        }

        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            state.unlocking_backup = true;
            state.status_error = None;
        }
        cx.notify();

        let path_for_task = path.clone();
        let task = self
            .runtime
            .spawn_blocking(move || backup::read_encrypted_backup_file(&path_for_task, &pass));

        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let same_file = matches!(
                    &view.modal,
                    Some(ActiveModal::Import(s)) if s.encrypted_backup_path.as_ref() == Some(&path)
                );
                if !same_file {
                    return;
                }
                match result {
                    Ok(Ok(accounts)) => {
                        let plan = plan_import(&view.accounts, &accounts);
                        let generation = view.accounts.generation();
                        let pass_input =
                            if let Some(ActiveModal::Import(state)) = view.modal.as_mut() {
                                state.unlocking_backup = false;
                                state.backup_unlocked = true;
                                state.status_error = None;
                                state.generation = generation;
                                state.plan_rows = plan;
                                Some(state.backup_passphrase_input.clone())
                            } else {
                                None
                            };
                        if let Some(input) = pass_input {
                            input.update(cx, |f, cx| f.clear(cx));
                        }
                    }
                    Ok(Err(err)) => {
                        if let Some(ActiveModal::Import(state)) = view.modal.as_mut() {
                            state.unlocking_backup = false;
                            state.status_error = Some(err.to_string());
                        }
                    }
                    Err(_) => {
                        if let Some(ActiveModal::Import(state)) = view.modal.as_mut() {
                            state.unlocking_backup = false;
                            state.status_error = Some("Backup unlock task failed.".into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn switch_import_tab(
        &mut self,
        tab: ImportTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            state.tab = tab;
            state.status_error = None;
            match tab {
                ImportTab::ShareCode => {
                    let fh = state.share_code_input.focus_handle(cx);
                    window.focus(&fh, cx);
                }
                ImportTab::Manual => {
                    let fh = state.manual_name_input.focus_handle(cx);
                    window.focus(&fh, cx);
                }
                ImportTab::Legacy => {}
            }
            cx.notify();
        }
    }

    pub fn browse_legacy_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_dialog_busy {
            return;
        }
        self.file_dialog_busy = true;
        let start = default_legacy_dir().filter(|p| p.exists());
        cx.spawn_in(window, async move |this, cx| {
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Select encrypted backup (.r2fabak) or Riot2FA accounts.json")
                .add_filter("Backup & Riot2FA files", &["r2fabak", "json"]);
            if let Some(dir) = start {
                dialog = dialog.set_directory(dir);
            }
            let picked = dialog.pick_file().await.map(|h| h.path().to_path_buf());
            let _ = this.update_in(cx, |view, window, cx| {
                view.file_dialog_busy = false;
                window.activate_window();
                let Some(chosen) = picked else {
                    return;
                };
                let mut next_state = match view.modal.clone() {
                    Some(ActiveModal::Import(s)) => s,
                    _ => return,
                };
                view.populate_legacy_preview(&mut next_state, chosen, window, cx);
                view.modal = Some(ActiveModal::Import(next_state));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cycle_import_row_action(&mut self, row_idx: usize, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            if let Some(row) = state.plan_rows.get_mut(row_idx) {
                let choices = ImportAction::available_for(&row.kind);
                if let Some(pos) = choices.iter().position(|&a| a == row.action) {
                    row.action = choices[(pos + 1) % choices.len()];
                }
            }
            cx.notify();
        }
    }

    pub fn toggle_import_migrate_fcm(&mut self, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
            state.migrate_fcm = !state.migrate_fcm;
            cx.notify();
        }
    }

    pub fn apply_legacy_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::Import(state)) = self.modal.clone() else {
            return;
        };
        let Some(summary) =
            self.edit_accounts(cx, |a| a.import(state.generation, &state.plan_rows))
        else {
            return;
        };
        let report = state
            .inspection
            .as_ref()
            .map(|source| {
                migrate(&self.storage, source, state.migrate_fcm, || {
                    self.fcm.reload_credentials()
                })
            })
            .unwrap_or_default();
        self.modal = None;
        if report.warnings.is_empty() {
            self.show_toast(summary.toast_message(), cx);
        } else {
            self.warn(
                "Import Finished With Warnings",
                format!(
                    "{}\n{}",
                    summary.toast_message(),
                    report.warnings.join("\n")
                ),
                cx,
            );
        }
        if !report.migrated {
            self.register_imported(summary.push_refresh_indices, window, cx);
        }
        cx.notify();
    }

    pub fn submit_share_code_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::Import(state)) = &self.modal else {
            return;
        };
        let raw = state.share_code_input.read(cx).value().to_string();
        match import_account(&raw) {
            Err(err) => {
                if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                    state.status_error = Some(err.to_string());
                }
                cx.notify();
            }
            Ok(acct) => {
                let plan = plan_import(&self.accounts, &[acct]);
                if let Some(ImportMatchKind::Blocked(reason)) = plan.first().map(|row| &row.kind) {
                    if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                        state.status_error = Some(reason.to_string());
                    }
                    cx.notify();
                    return;
                }
                if plan
                    .iter()
                    .any(|r| matches!(r.kind, ImportMatchKind::PuuidConflict { .. }))
                {
                    if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                        state.tab = ImportTab::Legacy;
                        state.source_path = Some(PathBuf::from("Share Code (Conflict)"));
                        state.encrypted_backup_path = None;
                        state.backup_unlocked = false;
                        state.unlocking_backup = false;
                        state.inspection = None;
                        state.legacy_error = None;
                        state.generation = self.accounts.generation();
                        state.plan_rows = plan;
                        state.migrate_fcm = false;
                    }
                    cx.notify();
                    return;
                }

                let Some(summary) = self.edit_accounts(cx, |a| a.import(a.generation(), &plan))
                else {
                    return;
                };
                self.modal = None;
                self.show_toast(summary.toast_message(), cx);
                self.register_imported(summary.push_refresh_indices, window, cx);
                cx.notify();
            }
        }
    }

    pub fn submit_manual_seed_import(&mut self, cx: &mut Context<Self>) {
        let Some(ActiveModal::Import(state)) = &self.modal else {
            return;
        };
        let name_raw = state.manual_name_input.read(cx).value().trim().to_string();
        let seed_raw = state.manual_seed_input.read(cx).value().trim().to_string();

        let Some(extracted) = extract_seed(&seed_raw) else {
            if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                state.status_error =
                    Some("Enter a Base32 TOTP secret or otpauth:// URI.".to_string());
            }
            cx.notify();
            return;
        };

        if let Err(err) = decode_seed(&extracted) {
            if let Some(ActiveModal::Import(state)) = self.modal.as_mut() {
                state.status_error = Some(err.to_string());
            }
            cx.notify();
            return;
        }

        let name = if name_raw.is_empty() {
            "Manual Account".to_string()
        } else {
            name_raw
        };
        let acct = Account::new(name, normalize_seed(&extracted));
        let plan = plan_import(&self.accounts, &[acct]);
        let Some(summary) = self.edit_accounts(cx, |a| a.import(a.generation(), &plan)) else {
            return;
        };
        self.modal = None;
        self.show_toast(summary.toast_message(), cx);
        cx.notify();
    }
}
