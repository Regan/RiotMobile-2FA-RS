pub mod ece_aesgcm;
pub mod mcs;
pub mod proto;
pub mod register;

use std::time::Duration;

use tokio::sync::watch;

use crate::core::debug_log::mask;
use crate::core::models::{FcmCredentials, MfaPushPayload};
use crate::core::storage::AppStorage;
use crate::net::fcm::mcs::{McsOutput, run_mcs_session};
use crate::net::fcm::register::checkin_or_register;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FcmStatus {
    Connecting,
    Connected,
    Reconnecting,
    Offline,
}

#[derive(Debug, Clone)]
pub enum FcmEvent {
    StatusChanged(FcmStatus),
    TokenReady(String),
    PushReceived(MfaPushPayload),
}

/// Handle to the background pure-Rust FCM/MCS supervisor running on Tokio.
#[derive(Clone)]
pub struct FcmServiceHandle {
    token_rx: watch::Receiver<Option<String>>,
    stop_tx: watch::Sender<bool>,
    reload_tx: tokio::sync::mpsc::UnboundedSender<Option<FcmCredentials>>,
}

impl FcmServiceHandle {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        storage: AppStorage,
        event_tx: async_channel::Sender<FcmEvent>,
    ) -> Self {
        let (token_tx, token_rx) = watch::channel::<Option<String>>(None);
        let (stop_tx, stop_rx) = watch::channel(false);
        let (reload_tx, reload_rx) = tokio::sync::mpsc::unbounded_channel();

        runtime.spawn(supervisor_loop(
            storage, event_tx, token_tx, stop_rx, reload_rx,
        ));

        Self {
            token_rx,
            stop_tx,
            reload_tx,
        }
    }

    pub fn current_token(&self) -> Option<String> {
        self.token_rx.borrow().clone()
    }

    /// Waits up to `timeout` for the FCM device token to become available.
    pub async fn wait_for_token(&self, timeout: Duration) -> Option<String> {
        if let Some(tok) = self.current_token() {
            return Some(tok);
        }
        let mut rx = self.token_rx.clone();
        let fut = async {
            loop {
                if rx.changed().await.is_err() {
                    return None;
                }
                if let Some(tok) = rx.borrow().clone() {
                    return Some(tok);
                }
            }
        };
        tokio::time::timeout(timeout, fut).await.ok().flatten()
    }

    /// Replaces active FCM credentials (e.g. after migrating `fcm_credentials.json` from Python)
    /// and restarts the MCS listener cleanly.
    pub fn reload_credentials(&self, creds: Option<FcmCredentials>) {
        let _ = self.reload_tx.send(creds);
    }

    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
    }
}

async fn supervisor_loop(
    storage: AppStorage,
    event_tx: async_channel::Sender<FcmEvent>,
    token_tx: watch::Sender<Option<String>>,
    mut stop_rx: watch::Receiver<bool>,
    mut reload_rx: tokio::sync::mpsc::UnboundedReceiver<Option<FcmCredentials>>,
) {
    let mut persistent_ids = storage.load_persistent_ids();
    let mut backoff_secs: u64 = 2;

    loop {
        if *stop_rx.borrow() {
            break;
        }
        let _ = event_tx
            .send(FcmEvent::StatusChanged(FcmStatus::Connecting))
            .await;

        let stored_creds = storage.load_fcm_credentials().ok().flatten();
        let mut creds_opt = None;
        for attempt in 0..5u32 {
            if *stop_rx.borrow() {
                return;
            }
            match checkin_or_register(stored_creds.clone()).await {
                Ok((creds, newly_registered)) => {
                    if newly_registered {
                        if storage.save_fcm_credentials(&creds).is_err() {
                            tracing::error!("Failed to save encrypted FCM credentials");
                        }
                    }
                    let token = creds.fcm_token().to_string();
                    tracing::debug!("FCM token ready: {}", mask(&token));
                    let _ = token_tx.send(Some(token.clone()));
                    let _ = event_tx.send(FcmEvent::TokenReady(token)).await;
                    creds_opt = Some(creds);
                    break;
                }
                Err(_) => {
                    let wait = (1u64 << attempt).min(30);
                    tracing::warn!(
                        "FCM checkin_or_register attempt {}/5 failed, retrying in {wait}s",
                        attempt + 1
                    );
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
                        _ = stop_rx.changed() => {
                            if *stop_rx.borrow() { return; }
                        }
                    }
                }
            }
        }

        let Some(creds) = creds_opt else {
            let _ = event_tx
                .send(FcmEvent::StatusChanged(FcmStatus::Offline))
                .await;
            tracing::error!("FCM registration failed after 5 attempts; retrying in 60s");
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => continue,
                Some(new_creds) = reload_rx.recv() => {
                    if let Some(c) = new_creds {
                        let _ = storage.save_fcm_credentials(&c);
                    }
                    persistent_ids = storage.load_persistent_ids();
                    continue;
                }
                _ = stop_rx.changed() => {
                    if *stop_rx.borrow() { return; }
                }
            }
            continue;
        };

        // Create a per-session cancellation token triggered either by global stop or credential reload
        let (session_stop_tx, session_stop_rx) = watch::channel(false);
        let initial_pids = persistent_ids.clone();
        let mut reload_requested = false;
        let mut did_connect = false;

        {
            let mut session_fut = Box::pin(run_mcs_session(
                &creds,
                &initial_pids,
                session_stop_rx,
                |out| match out {
                    McsOutput::Connected => {
                        did_connect = true;
                        let _ = event_tx.try_send(FcmEvent::StatusChanged(FcmStatus::Connected));
                    }
                    McsOutput::Push {
                        payload,
                        persistent_id,
                    } => {
                        if let Some(pid) = persistent_id {
                            if !pid.is_empty() && !persistent_ids.contains(&pid) {
                                persistent_ids.push(pid);
                                let _ = storage.save_persistent_ids(&persistent_ids);
                            }
                        }
                        let _ = event_tx.try_send(FcmEvent::PushReceived(payload));
                    }
                    McsOutput::SkippedPersistentId(pid) => {
                        if !pid.is_empty() && !persistent_ids.contains(&pid) {
                            persistent_ids.push(pid);
                            let _ = storage.save_persistent_ids(&persistent_ids);
                        }
                    }
                },
            ));

            loop {
                tokio::select! {
                    res = &mut session_fut => {
                        if res.is_err() {
                            tracing::warn!("MCS session ended with an error");
                        }
                        break;
                    }
                    Some(new_creds) = reload_rx.recv() => {
                        tracing::info!("FCM credential reload requested; restarting MCS session");
                        if let Some(c) = new_creds {
                            let _ = storage.save_fcm_credentials(&c);
                        }
                        reload_requested = true;
                        let _ = session_stop_tx.send(true);
                    }
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            let _ = session_stop_tx.send(true);
                            let _ = session_fut.await;
                            return;
                        }
                    }
                }
            }
        }

        if did_connect {
            backoff_secs = 2;
        }

        if *stop_rx.borrow() {
            return;
        }
        if reload_requested {
            persistent_ids = storage.load_persistent_ids();
            backoff_secs = 2;
            continue;
        }

        let _ = event_tx
            .send(FcmEvent::StatusChanged(FcmStatus::Reconnecting))
            .await;
        tracing::debug!("Reconnecting to MCS in {backoff_secs}s");
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
            Some(new_creds) = reload_rx.recv() => {
                if let Some(c) = new_creds {
                    let _ = storage.save_fcm_credentials(&c);
                }
                persistent_ids = storage.load_persistent_ids();
                backoff_secs = 2;
                continue;
            }
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() { return; }
            }
        }
        backoff_secs = (backoff_secs * 2).min(60);
    }
}
