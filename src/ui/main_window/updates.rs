use super::{ActiveModal, MainWindow, UpdateModalState};
use crate::net::updater::{UpdateInfo, check_for_update, launch_swap};
use crate::services::updates::{UpdateError, download};
use gpui::{Context, Window};
use std::sync::{Arc, atomic::AtomicBool};

impl UpdateModalState {
    pub(super) fn new(info: UpdateInfo) -> Self {
        Self {
            info,
            downloading: false,
            done_bytes: 0,
            total_bytes: 0,
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl MainWindow {
    pub fn manual_check_for_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveModal::Settings {
            checking_update, ..
        }) = self.modal.as_mut()
        {
            if *checking_update {
                return;
            }
            *checking_update = true;
            cx.notify();
        }
        let rt = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = rt.spawn(check_for_update()).await;
            let _ = this.update(cx, |view, cx| {
                let Some(ActiveModal::Settings {
                    checking_update: busy,
                    ..
                }) = view.modal.as_mut()
                else {
                    return;
                };
                if !*busy {
                    return;
                }
                *busy = false;
                match result {
                    Ok(Ok(Some(info))) => {
                        view.modal = Some(ActiveModal::Update(UpdateModalState::new(info)))
                    }
                    Ok(Ok(None)) => view.show_toast("You're on the latest version", cx),
                    _ => view.warn(
                        "Update Check Failed",
                        "Could not check for updates. Try again later.",
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn begin_update_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveModal::Update(state)) = self.modal.as_mut() else {
            return;
        };
        if state.info.asset_url.is_none() {
            let _ = open::that(&state.info.url);
            self.modal = None;
            cx.notify();
            return;
        }

        if state.downloading {
            return;
        }
        state.downloading = true;
        state.cancel_flag = Arc::new(AtomicBool::new(false));
        let info = state.info.clone();
        let cancel = state.cancel_flag.clone();
        cx.notify();

        let (prog_tx, prog_rx) = async_channel::bounded::<(u64, u64)>(1);
        let rt = self.runtime.clone();

        let progress_id = cancel.clone();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok((done, total)) = prog_rx.recv().await {
                let res = this.update(cx, |view, cx| {
                    if let Some(ActiveModal::Update(st)) = view.modal.as_mut()
                        && Arc::ptr_eq(&st.cancel_flag, &progress_id)
                    {
                        st.done_bytes = done;
                        st.total_bytes = total;
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            let result = rt.spawn(download(info, cancel.clone(), prog_tx)).await;
            let _ = this.update(cx, |view, cx| {
                let Some(ActiveModal::Update(active)) = &view.modal else {
                    return;
                };
                if !Arc::ptr_eq(&active.cancel_flag, &cancel) {
                    return;
                }
                if view.login.prevents_exit() {
                    view.warn(
                        "Update paused",
                        "Finish saving your new account, then check for updates again.",
                        cx,
                    );
                    return;
                }
                let result = match result {
                    Ok(res) => res.and_then(|update| update.launch(launch_swap)),
                    Err(_) => {
                        view.warn("Update Failed", "The download task failed.", cx);
                        return;
                    }
                };
                match result {
                    Ok(()) => {
                        view.fcm.stop();
                        cx.quit();
                    }
                    Err(UpdateError::Cancelled(_)) => view.close_modal(cx),
                    Err(err) => view.warn("Update Failed", err.to_string(), cx),
                }
            });
        })
        .detach();
    }
}
