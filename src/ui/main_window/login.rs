use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Context, Window};

use super::{AccountKey, ActiveModal, MainWindow};
use crate::services::accounts::Snapshot;
use crate::services::login::{LoginError, LoginResult, login};

impl MainWindow {
    pub(super) fn start_add_via_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.login_busy {
            self.cancel_login(cx);
            return;
        }
        self.start_login(None, window, cx);
    }

    pub(super) fn cancel_login(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.login_cancel {
            cancel.store(true, Ordering::Relaxed);
            self.show_toast("Cancelling browser sign-in…", cx);
        }
    }

    pub(super) fn refresh_session_via_login(
        &mut self,
        key: AccountKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.edit_accounts(cx, |book| book.snapshot(key)) else {
            return;
        };
        self.start_login(Some(target), window, cx);
    }

    fn start_login(
        &mut self,
        target: Option<Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.login_busy {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.login_busy = true;
        self.login_cancel = Some(cancel.clone());
        self.menu_account = None;
        let name = target.as_ref().map_or("Riot", |t| t.account.name.as_str());
        self.show_toast(
            format!("Sign into {name} in the browser (check \"Stay signed in\")"),
            cx,
        );
        let task = self.runtime.spawn(login(
            self.api.clone(),
            self.fcm.clone(),
            self.settings.custom_browser_path.clone(),
            target,
            self.accounts
                .iter()
                .filter_map(|a| a.riot_id_key().map(str::to_owned))
                .collect(),
            cancel,
        ));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            let _ = this.update(cx, |view, cx| {
                view.login_busy = false;
                view.login_cancel = None;
                match outcome {
                    Ok(Ok(result)) => view.finish_login(result, cx),
                    Ok(Err(LoginError::Cancelled)) => {}
                    Ok(Err(LoginError::Request(err))) => {
                        view.modal = Some(ActiveModal::Error {
                            title: "Login Failed".into(),
                            message: err.to_string(),
                            details: crate::core::errors::describe_error(&err),
                            expanded: false,
                            copied: false,
                        });
                    }
                    Ok(Err(err)) => view.warn("Login Incomplete", err.to_string(), cx),
                    Err(_) => view.warn("Login Failed", "The background login task failed.", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_login(&mut self, result: LoginResult, cx: &mut Context<Self>) {
        let LoginResult {
            key,
            account,
            verification_failed,
            push,
        } = result;
        let short = account.has_sso() && account.sso_expires.is_none();
        let name = account.name.clone();
        let (title, mut message) = if let Some(key) = key {
            if self
                .edit_accounts(cx, |a| a.update(Snapshot { key, account }))
                .is_none()
            {
                return;
            }
            (
                "Session Refreshed",
                format!("Session refreshed for {name} (2FA seed preserved)."),
            )
        } else {
            if self.edit_accounts(cx, |a| a.add(account)).is_none() {
                return;
            }
            (
                "Account Added",
                format!("2FA added and encrypted for {name}."),
            )
        };
        let is_warning = short || verification_failed || push.is_err();
        match push {
            Ok(()) => message.push_str("\n\nPush approval is active on this PC."),
            Err(e) => message.push_str(&format!("\n\nPush unavailable. {e}")),
        }
        if verification_failed {
            message.push_str("\n\nMFA was enabled and saved, but verification failed. Check the code before signing out.");
        }
        if short {
            message.push_str("\n\nRiot issued a short session. Codes keep working, but push and QR may expire in a few days.");
        }
        self.modal = Some(ActiveModal::Notice {
            title: title.into(),
            message,
            is_warning,
        });
    }
}
