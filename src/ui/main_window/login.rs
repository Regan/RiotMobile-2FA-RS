use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Context, Window};

use super::{Account, AccountKey, ActiveModal, MainWindow};
use crate::services::accounts::{EditError, Snapshot};
use crate::services::login::{LoginError, LoginResult, finish_login, prepare_login};

#[derive(Default)]
pub(super) enum LoginState {
    #[default]
    Idle,
    Checking(Arc<AtomicBool>),
    Saving,
    Retry {
        account: Box<Account>,
        staged: bool,
    },
    Finishing,
}

impl LoginState {
    pub(super) fn busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(super) fn prevents_exit(&self) -> bool {
        matches!(self, Self::Saving | Self::Retry { staged: false, .. })
    }

    pub(super) fn cancel(&self) {
        if let Self::Checking(flag) = self {
            flag.store(true, Ordering::Release);
        }
    }

    fn begin_save(&mut self) -> bool {
        if matches!(self, Self::Checking(cancel) if !cancel.load(Ordering::Acquire)) {
            *self = Self::Saving;
            true
        } else {
            false
        }
    }

    pub(super) fn button(&self) -> (&'static str, &'static str) {
        match self {
            Self::Idle => ("+ Add", "Sign in to Riot in your browser to add an account"),
            Self::Checking(flag) if flag.load(Ordering::Acquire) => {
                ("Cancelling…", "Waiting for sign-in to stop")
            }
            Self::Checking(_) => ("Cancel login", "Cancel the in-progress browser sign-in"),
            Self::Saving => ("Saving…", "Please wait while the account is saved"),
            Self::Retry { .. } => (
                "Retry save",
                "Save the pending account without signing in again",
            ),
            Self::Finishing => (
                "Finishing…",
                "Account saved. Checking the session and setting up push",
            ),
        }
    }
}

impl MainWindow {
    pub(super) fn recover_login(&mut self, cx: &mut Context<Self>) {
        match self.storage.pending_enrollment() {
            Ok(Some(account)) => {
                if self.accounts.iter().any(|a| {
                    a.normalized_seed() == account.normalized_seed()
                        || (a.riot_id_key().is_some()
                            && a.riot_id_key() == account.riot_id_key())
                }) {
                    if self.storage.clear_pending_enrollment().is_err() {
                        self.warn("Recovery file unavailable", "Saved account found. Check file permissions before adding another account.", cx);
                    }
                    return;
                }
                self.login = LoginState::Retry { account: Box::new(account), staged: true };
                self.warn("Interrupted enrollment", "An encrypted account is waiting to be saved. Click Retry save to finish adding it without another sign-in.", cx);
            }
            Err(_) => self.warn("Recovery file unavailable", "Cannot read pending-enrollment.dat. Keep the file and check your Windows profile and permissions before adding another account.", cx),
            Ok(None) => {}
        }
    }

    pub(super) fn start_add_via_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.login {
            LoginState::Checking(_) => {
                self.login.cancel();
                self.show_toast("Cancelling browser sign-in…", cx);
            }
            LoginState::Retry { account, staged } => {
                let result = LoginResult {
                    account: (**account).clone(),
                    key: None,
                    staged: *staged,
                };
                self.save_login(result, window, cx);
            }
            LoginState::Idle => {
                self.recover_login(cx);
                if matches!(self.storage.pending_enrollment(), Ok(None)) {
                    self.start_login(None, window, cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn refresh_session_via_login(
        &mut self,
        key: AccountKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.login.busy() {
            self.show_toast("Finish the current sign-in first.", cx);
            return;
        }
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
        if self.login.busy() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.login = LoginState::Checking(cancel.clone());
        self.menu_account = None;
        let name = target.as_ref().map_or("Riot", |t| t.account.name.as_str());
        self.show_toast(
            format!("Sign into {name} in the browser (check \"Stay signed in\")"),
            cx,
        );
        let task = self.runtime.spawn(prepare_login(
            self.api.clone(),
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
            let commit = this.update(cx, |view, cx| {
                // Serialize cancellation, Quit and the irreversible transition on GPUI.
                if !view.login.begin_save() {
                    view.login = LoginState::Idle;
                    view.show_toast("Sign-in cancelled", cx);
                    return None;
                }
                cx.notify();
                match outcome {
                    Ok(Ok(prepared)) => Some(
                        view.runtime
                            .spawn(prepared.commit(view.api.clone(), view.storage.clone())),
                    ),
                    Ok(Err(e)) => {
                        view.login_failed(Some(e), cx);
                        None
                    }
                    Err(_) => {
                        view.login_failed(None, cx);
                        None
                    }
                }
            });
            let Ok(Some(commit)) = commit else { return };
            let result = commit.await;
            let _ = this.update_in(cx, |view, window, cx| match result {
                Ok(Ok(result)) => view.save_login(result, window, cx),
                Ok(Err(error)) => view.login_failed(Some(error), cx),
                Err(_) => view.login_failed(None, cx),
            });
        })
        .detach();
    }

    fn login_failed(&mut self, error: Option<LoginError>, cx: &mut Context<Self>) {
        self.login = LoginState::Idle;
        match error {
            Some(LoginError::Cancelled) => {}
            Some(LoginError::Request(err)) => {
                self.modal = Some(ActiveModal::Error {
                    title: "Login Failed".into(),
                    message: err.to_string(),
                    details: crate::core::errors::describe_error(&err),
                    expanded: false,
                    copied: false,
                });
            }
            Some(err) => self.warn("Login Incomplete", err.to_string(), cx),
            None => self.warn("Login Failed", "The background login task failed.", cx),
        }
        cx.notify();
    }

    fn save_login(&mut self, result: LoginResult, window: &mut Window, cx: &mut Context<Self>) {
        let LoginResult {
            key,
            account,
            staged,
        } = result;
        let new = key.is_none();
        let saved = if let Some(key) = key {
            let Some(saved) = self.edit_accounts(cx, |book| book.update(Snapshot { key, account }))
            else {
                self.login = LoginState::Idle;
                return;
            };
            saved
        } else {
            match self.try_edit_accounts(cx, |book| book.add(account.clone())) {
                Ok(()) => {}
                Err(EditError::Duplicate) => {
                    if staged && self.storage.clear_pending_enrollment().is_err() {
                        tracing::warn!("Could not remove duplicate pending enrollment file");
                    }
                    self.login = LoginState::Idle;
                    self.warn("Already saved", EditError::Duplicate.to_string(), cx);
                    return;
                }
                Err(_) => {
                    let staged = staged || self.storage.stage_enrollment(&account).is_ok();
                    self.login = LoginState::Retry {
                        account: Box::new(account),
                        staged,
                    };
                    let hint = if staged {
                        "An encrypted recovery copy is saved."
                    } else {
                        "Keep this app open. The new seed is only in memory."
                    };
                    self.warn(
                        "Enrollment needs saving",
                        format!(
                            "Riot issued a seed but the vault could not save it. {hint} Check disk space and permissions, then click Retry save."
                        ),
                        cx,
                    );
                    return;
                }
            }
            if staged && self.storage.clear_pending_enrollment().is_err() {
                tracing::warn!("Could not remove completed enrollment file");
            }
            self.accounts.key(self.accounts.len() - 1)
        };
        self.login = LoginState::Finishing;
        self.show_toast("Account saved. Setting up push…", cx);
        let snapshot = self.accounts.snapshot(saved).expect("just saved account");
        let task = self.runtime.spawn(finish_login(
            self.api.clone(),
            self.fcm.clone(),
            snapshot,
            new,
        ));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                view.login = LoginState::Idle;
                cx.notify();
                let Ok((snapshot, verification_failed, push)) = result else {
                    view.warn("Account saved", "Could not finish checking the session. Check the code and re-register push.", cx);
                    return;
                };
                if !view.accounts.current(snapshot.key) { return; }
                let short = snapshot.account.has_sso() && snapshot.account.sso_expires.is_none();
                let name = snapshot.account.name.clone();
                if view.edit_accounts(cx, |book| book.update(snapshot)).is_none() {
                    view.warn("Account saved", "The seed is saved, but the refreshed session could not be saved. Refresh the session and retry.", cx);
                    return;
                }
                let (title, mut message) = if new {
                    ("Account Added", format!("2FA added and encrypted for {name}."))
                } else {
                    ("Session Refreshed", format!("Session refreshed for {name} (2FA seed preserved)."))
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
                view.modal = Some(ActiveModal::Notice { title: title.into(), message, is_warning });
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_wins_until_commit_and_exit_waits_for_durable_storage() {
        let checking = || LoginState::Checking(Arc::new(AtomicBool::new(false)));
        let mut cancelled = checking();
        cancelled.cancel();
        assert!(!cancelled.begin_save());
        let mut committed = checking();
        assert!(committed.begin_save());
        committed.cancel();
        assert!(committed.prevents_exit());
        for staged in [true, false] {
            let retry = LoginState::Retry {
                account: Box::new(Account::new("pending", "BA")),
                staged,
            };
            assert_eq!(retry.prevents_exit(), !staged);
        }
        assert!(!LoginState::Finishing.prevents_exit());
    }
}
