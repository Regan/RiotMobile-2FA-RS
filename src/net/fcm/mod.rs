pub mod ece_aesgcm;
pub mod mcs;
pub mod proto;
pub mod register;

use std::time::Duration;

use tokio::sync::watch;

use crate::core::debug_log::mask;
use crate::core::models::MfaPushPayload;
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
    PushReceived(Box<MfaPushPayload>),
    /// Emitted when a newly registered FCM device token replaces or initializes device credentials.
    DeviceTokenChanged,
}

/// Handle to the background pure-Rust FCM/MCS supervisor running on Tokio.
#[derive(Clone)]
pub struct FcmServiceHandle {
    token_rx: watch::Receiver<Option<String>>,
    stop_tx: watch::Sender<bool>,
    reload_tx: tokio::sync::mpsc::UnboundedSender<()>,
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

    /// Storage is the only source of truth. Never write a second, queued copy of credentials.
    pub fn reload_credentials(&self) -> bool {
        self.reload_tx.send(()).is_ok()
    }

    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
    }
}

fn load_history(storage: &AppStorage) -> Vec<String> {
    storage.load_persistent_ids().unwrap_or_else(|_| {
        tracing::warn!("Could not read push history. Existing file left unchanged.");
        Vec::new()
    })
}

fn remember(storage: &AppStorage, ids: &mut Vec<String>, pid: String) {
    if pid.is_empty() || ids.contains(&pid) {
        return;
    }
    match storage.merge_persistent_ids(std::slice::from_ref(&pid)) {
        Ok(merged) => *ids = merged,
        Err(_) => {
            tracing::warn!("Could not save push history");
            ids.push(pid);
            let extra = ids
                .len()
                .saturating_sub(crate::core::storage::MAX_PERSISTENT_IDS);
            ids.drain(..extra);
        }
    }
}

async fn supervisor_loop(
    storage: AppStorage,
    event_tx: async_channel::Sender<FcmEvent>,
    token_tx: watch::Sender<Option<String>>,
    mut stop_rx: watch::Receiver<bool>,
    mut reload_rx: tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    let mut persistent_ids = load_history(&storage);
    let mut backoff_secs: u64 = 2;

    'supervisor: loop {
        if *stop_rx.borrow() {
            break;
        }
        let _ = event_tx
            .send(FcmEvent::StatusChanged(FcmStatus::Connecting))
            .await;

        let (revision, stored_creds) = match storage.load_fcm_credentials() {
            Ok(creds) => creds,
            Err(_) => {
                tracing::error!(
                    "Could not read encrypted push credentials. Existing file left unchanged."
                );
                let _ = token_tx.send(None);
                let _ = event_tx
                    .send(FcmEvent::StatusChanged(FcmStatus::Offline))
                    .await;
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                    Some(()) = reload_rx.recv() => persistent_ids = load_history(&storage),
                    _ = stop_rx.changed() => return,
                }
                continue;
            }
        };
        let mut creds_opt = None;
        for attempt in 0..5u32 {
            if *stop_rx.borrow() {
                return;
            }
            match checkin_or_register(stored_creds.clone()).await {
                Ok((creds, newly_registered)) => {
                    match storage.finish_registration(revision, newly_registered.then_some(&creds))
                    {
                        Ok(true) => {}
                        Ok(false) => continue 'supervisor,
                        Err(_) => {
                            tracing::error!("Failed to save encrypted FCM credentials");
                            break;
                        }
                    }
                    let token = creds.fcm_token().to_string();
                    tracing::debug!("FCM token ready: {}", mask(&token));
                    let _ = token_tx.send(Some(token));
                    if newly_registered {
                        let _ = event_tx.send(FcmEvent::DeviceTokenChanged).await;
                    }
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
            let _ = token_tx.send(None);
            tracing::error!("FCM registration unavailable. Retrying in 60s");
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => continue,
                Some(()) = reload_rx.recv() => {
                    persistent_ids = load_history(&storage);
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
                            remember(&storage, &mut persistent_ids, pid);
                        }
                        let _ = event_tx.try_send(FcmEvent::PushReceived(payload));
                    }
                    McsOutput::SkippedPersistentId(pid) => {
                        remember(&storage, &mut persistent_ids, pid);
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
                    Some(()) = reload_rx.recv() => {
                        tracing::info!("FCM credential reload requested; restarting MCS session");
                        let _ = token_tx.send(None);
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
            persistent_ids = load_history(&storage);
            backoff_secs = 2;
            continue;
        }

        let _ = event_tx
            .send(FcmEvent::StatusChanged(FcmStatus::Reconnecting))
            .await;
        tracing::debug!("Reconnecting to MCS in {backoff_secs}s");
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
            Some(()) = reload_rx.recv() => {
                persistent_ids = load_history(&storage);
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
