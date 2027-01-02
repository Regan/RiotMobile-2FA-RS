use gpui::{Context, Window};

use super::{Account, AccountKey, ActiveModal, MainWindow};
use crate::core::errors::describe_error;
use crate::net::riot_api::parse_qr_login;
use crate::services::{qr, session::SessionError};
use crate::ui::mfa_prompt_window::format_attempted_time;
use crate::ui::modals::{QrConfirmState, build_qr_account_choices};
use crate::ui::qr_scanner_window::QrScannerWindow;

impl MainWindow {
    pub(super) fn start_qr_scan(
        &mut self,
        prebound: Option<AccountKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.qr_busy {
            return;
        }
        if prebound.is_none() && !self.accounts.iter().any(Account::has_qr_capability) {
            self.modal = Some(ActiveModal::Notice {
                title: "No Usable Account".to_string(),
                message: "QR sign-in requires an account added with Riot login (or imported with an SSO session).".to_string(),
                is_warning: true,
            });
            cx.notify();
            return;
        }

        self.qr_busy = true;
        self.menu_account = None;
        let (tx, rx) = async_channel::bounded(1);
        QrScannerWindow::open(self.runtime.clone(), tx, cx);

        cx.spawn_in(window, async move |this, cx| {
            let scanned = rx.recv().await.ok().flatten();
            let _ = this.update_in(cx, |view, window, cx| {
                view.qr_busy = false;
                let Some(qr_text) = scanned else {
                    cx.notify();
                    return;
                };
                let Some((suuid, cluster)) = parse_qr_login(&qr_text) else {
                    view.modal = Some(ActiveModal::Notice {
                        title: "Not a Riot QR".to_string(),
                        message: "That QR code isn't a Riot sign-in code.".to_string(),
                        is_warning: true,
                    });
                    cx.notify();
                    return;
                };

                if let Some(key) = prebound {
                    view.begin_qr_session_fetch(key, suuid, cluster, window, cx);
                } else {
                    let choices = build_qr_account_choices(&view.accounts);
                    if choices.is_empty() {
                        view.modal = Some(ActiveModal::Notice {
                            title: "No Usable Account".to_string(),
                            message: "QR sign-in needs an account with a saved Riot login session."
                                .to_string(),
                            is_warning: true,
                        });
                    } else {
                        view.modal = Some(ActiveModal::AccountPicker {
                            suuid,
                            cluster,
                            choices,
                        });
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn begin_qr_session_fetch(
        &mut self,
        key: AccountKey,
        suuid: String,
        cluster: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.qr_busy {
            return;
        }
        let Some(mut snapshot) = self.edit_accounts(cx, |a| a.snapshot(key)) else {
            return;
        };
        self.qr_busy = true;
        self.modal = None;
        self.show_toast("Checking QR sign-in request…", cx);
        let api = self.api.clone();
        let reverse_geocode_enabled = self.settings.reverse_geocode_enabled;
        let task = self.runtime.spawn(async move {
            let result = qr::fetch(
                &api,
                &mut snapshot.account,
                &suuid,
                &cluster,
                reverse_geocode_enabled,
            )
            .await;
            (snapshot, suuid, cluster, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                view.qr_busy = false;
                let Ok((snapshot, suuid, cluster, result)) = result else {
                    view.warn("QR Sign-In Error", "The QR lookup task failed.", cx);
                    return;
                };
                let account_name = snapshot.account.name.clone();
                let Some(key) = view.edit_accounts(cx, |a| a.update(snapshot)) else {
                    return;
                };
                match result {
                    Ok(request) => {
                        view.modal = Some(ActiveModal::QrConfirm(QrConfirmState {
                            key,
                            account_name,
                            suuid,
                            cluster,
                            location_text: request.location,
                            maps_url: request.maps_url,
                            time_text: request
                                .timestamp_ms
                                .map(|ms| format_attempted_time(Some(ms))),
                            busy: false,
                        }));
                    }
                    Err(err) if err.is::<SessionError>() => {
                        view.warn("QR Sign-In Error", err.to_string(), cx)
                    }
                    Err(err) => {
                        view.modal = Some(ActiveModal::Error {
                            title: "QR Sign-In Error".into(),
                            message: "Could not load the sign-in request.".into(),
                            details: describe_error(&err),
                            expanded: false,
                            copied: false,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn approve_qr_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::QrConfirm(state)) = self.modal.as_mut() else {
            return;
        };
        if state.busy {
            return;
        }
        let Some(token) = self
            .accounts
            .lookup(state.key)
            .and_then(|a| a.access_token.clone())
        else {
            self.warn(
                "Account changed",
                "Scan the QR code again to confirm the current account.",
                cx,
            );
            return;
        };
        state.busy = true;
        let suuid = state.suuid.clone();
        let cluster = state.cluster.clone();
        let acct_name = state.account_name.clone();
        let key = state.key;
        cx.notify();

        let api = self.api.clone();
        let task = self.runtime.spawn(async move {
            let result = qr::approve(&api, &token, &suuid, &cluster).await;
            (suuid, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = task.await;
            let _ = this.update(cx, |view, cx| {
                let Some(ActiveModal::QrConfirm(active)) = &view.modal else {
                    return;
                };
                if active.key != key || !active.busy {
                    return;
                }
                match response {
                    Ok((id, _)) if id != active.suuid => {}
                    Ok((_, Ok(true))) => {
                        view.modal = None;
                        view.show_toast(format!("Signed in {acct_name} ✓"), cx);
                    }
                    Ok((_, Ok(false))) => view.warn(
                        "Sign-In Not Confirmed",
                        "Riot did not confirm the QR sign-in.",
                        cx,
                    ),
                    Ok((_, Err(err))) => {
                        view.modal = Some(ActiveModal::Error {
                            title: "QR Sign-In Failed".into(),
                            message: err.to_string(),
                            details: describe_error(&err),
                            expanded: false,
                            copied: false,
                        });
                    }
                    Err(_) => view.warn("QR Sign-In Failed", "The sign-in task failed.", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
