use std::time::Duration;

use gpui::{Context, Window};

use super::{AccountKey, ActiveModal, MainWindow};
use crate::services::push::{self, PushError};

#[derive(Clone, Copy)]
enum Mode {
    Single,
    All,
    Import,
    AutoRepair,
}

impl MainWindow {
    pub(super) fn reregister_push_single(
        &mut self,
        key: AccountKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_push_repair(vec![key], Mode::Single, window, cx);
    }

    pub fn reregister_push_all_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<AccountKey> = (0..self.accounts.len())
            .filter(|&i| self.accounts[i].has_sso() || self.accounts[i].access_token.is_some())
            .map(|i| self.accounts.key(i))
            .collect();
        if keys.is_empty() {
            self.warn(
                "No SSO Accounts",
                "None of your saved accounts have a Riot login session. Use ⋮ → Refresh Session (Login) on an account first.",
                cx,
            );
            return;
        }
        if self.push_repair_all_busy {
            return;
        }
        self.push_repair_all_busy = true;
        if let Some(ActiveModal::Settings {
            registering_all_push,
            ..
        }) = self.modal.as_mut()
        {
            *registering_all_push = true;
            cx.notify();
        }
        self.start_push_repair(keys, Mode::All, window, cx);
    }

    pub(super) fn register_imported(
        &mut self,
        mut indices: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if indices.is_empty() {
            return;
        }
        indices.sort_unstable();
        indices.dedup();
        let keys = indices.into_iter().map(|i| self.accounts.key(i)).collect();
        self.start_push_repair(keys, Mode::Import, window, cx);
    }

    pub(super) fn auto_repair_push_accounts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys: Vec<AccountKey> = (0..self.accounts.len())
            .filter(|&i| self.accounts[i].has_sso() || self.accounts[i].access_token.is_some())
            .map(|i| self.accounts.key(i))
            .collect();
        if keys.is_empty() {
            return;
        }
        tracing::info!(
            "FCM device token changed; auto-re-registering {} SSO account(s)",
            keys.len()
        );
        self.start_push_repair(keys, Mode::AutoRepair, window, cx);
    }

    fn start_push_repair(
        &mut self,
        keys: Vec<AccountKey>,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut work = Vec::with_capacity(keys.len());
        for key in keys {
            let Some(s) = self.edit_accounts(cx, |a| a.snapshot(key)) else {
                if matches!(mode, Mode::All) {
                    self.push_repair_all_busy = false;
                }
                return;
            };
            work.push(s);
        }
        if let (Mode::Single, [item]) = (mode, work.as_slice()) {
            let account = &item.account;
            if !account.has_sso() && account.access_token.is_none() {
                self.warn("Login Session Needed", PushError::NoSession.to_string(), cx);
                return;
            }
            self.show_toast(format!("Re-registering push for {}…", account.name), cx);
        }
        let api = self.api.clone();
        let fcm = self.fcm.clone();
        let timeout = if matches!(mode, Mode::Import) { 30 } else { 20 };
        let task = self.runtime.spawn(async move {
            let device = fcm.wait_for_token(Duration::from_secs(timeout));
            push::repair_batch(&api, work, device).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await.unwrap_or(Err(PushError::Task));
            let _ = this.update(cx, |view, cx| {
                if matches!(mode, Mode::All) {
                    view.push_repair_all_busy = false;
                    if let Some(ActiveModal::Settings {
                        registering_all_push,
                        ..
                    }) = view.modal.as_mut()
                    {
                        *registering_all_push = false;
                    }
                }
                let push::Summary {
                    registered,
                    failures,
                } = match result {
                    Ok(batch) => {
                        let Some(summary) = view.edit_accounts(cx, |a| batch.apply(a)) else {
                            return;
                        };
                        summary
                    }
                    Err(err) => push::Summary {
                        registered: 0,
                        failures: vec![err.to_string()],
                    },
                };
                // Never destroy an unrelated active dialog (e.g. Export, Import, Rename, Update).
                let can_show_modal =
                    view.modal.is_none() || matches!(view.modal, Some(ActiveModal::Settings { .. }));
                match mode {
                    Mode::Import if failures.is_empty() => {}
                    Mode::AutoRepair if failures.is_empty() => {
                        if registered > 0 {
                            view.show_toast("Push device re-registered", cx);
                        }
                    }
                    Mode::AutoRepair => {
                        if can_show_modal {
                            view.warn(
                                "Push Device Updated",
                                format!(
                                    "This PC's push registration changed. Re-registered {registered} account(s), but some need attention:\n{}",
                                    failures.join("\n")
                                ),
                                cx,
                            );
                        } else {
                            view.show_toast(
                                format!(
                                    "Push device updated ({registered} ok, {} failed)",
                                    failures.len()
                                ),
                                cx,
                            );
                        }
                    }
                    Mode::Single if failures.is_empty() => {
                        view.show_toast("Push registration succeeded", cx)
                    }
                    Mode::Import => {
                        if can_show_modal {
                            view.warn(
                                "Accounts Imported",
                                format!(
                                    "Some push registrations need attention.\n{}",
                                    failures.join("\n")
                                ),
                                cx,
                            );
                        } else {
                            view.show_toast(
                                format!(
                                    "Imported push setup: {} account(s) need attention",
                                    failures.len()
                                ),
                                cx,
                            );
                        }
                    }
                    _ => {
                        if can_show_modal {
                            view.modal = Some(ActiveModal::Notice {
                                title: "Push Repair Summary".into(),
                                message: format!(
                                    "Push registered for {registered} account(s).\n{}",
                                    failures.join("\n")
                                ),
                                is_warning: !failures.is_empty(),
                            });
                            cx.notify();
                        } else if failures.is_empty() {
                            view.show_toast(
                                format!("Push registered for {registered} account(s)"),
                                cx,
                            );
                        } else {
                            view.show_toast(
                                format!(
                                    "Push repair: {registered} registered, {} failed",
                                    failures.len()
                                ),
                                cx,
                            );
                        }
                    }
                }
            });
        })
        .detach();
    }
}
