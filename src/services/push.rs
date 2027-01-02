use anyhow::Result;

use super::accounts::{AccountRepository, Accounts, EditError, Snapshot};
use super::session::{SessionApi, SessionError, access_token};
use crate::core::models::Account;
use crate::net::riot_api::RiotApiClient;

pub(crate) trait PushRegistrar {
    async fn register(&self, token: &str, device: &str) -> Result<()>;
}

impl PushRegistrar for RiotApiClient {
    async fn register(&self, token: &str, device: &str) -> Result<()> {
        self.register_mfa_push_device(token, device).await
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum PushError {
    #[error("No saved session. Use Refresh Session to enable push.")]
    NoSession,
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error("Push registration failed. Try again later.")]
    Registration,
    #[error("The account changed during registration. Try again.")]
    Stale,
    #[error("The push listener is not ready. Wait for the green Push indicator and retry.")]
    NotReady,
    #[error("The account ID is unavailable.")]
    MissingId,
    #[error("The background task failed. Retry push registration.")]
    Task,
}

pub(crate) async fn register_device(
    api: &impl PushRegistrar,
    token: &str,
    device: &str,
) -> Result<(), PushError> {
    api.register(token, device).await.map_err(|_| {
        tracing::warn!("Push device registration failed");
        PushError::Registration
    })
}

async fn repair(
    api: &(impl SessionApi + PushRegistrar),
    account: &mut Account,
    device: &str,
) -> Result<(), PushError> {
    if !account.has_sso() && account.access_token.is_none() {
        return Err(PushError::NoSession);
    }
    let token = access_token(api, account).await?;
    register_device(api, token, device).await
}

pub(crate) struct Batch(Vec<(Snapshot, Result<(), PushError>)>);

#[derive(Default)]
pub(crate) struct Summary {
    pub registered: usize,
    pub failures: Vec<String>,
}

pub(crate) async fn repair_batch(
    api: &(impl SessionApi + PushRegistrar),
    work: Vec<Snapshot>,
    device: impl Future<Output = Option<String>>,
) -> Result<Batch, PushError> {
    let device = device.await.ok_or(PushError::NotReady)?;
    let mut results = Vec::with_capacity(work.len());
    for mut snapshot in work {
        let status = repair(api, &mut snapshot.account, &device).await;
        results.push((snapshot, status));
    }
    Ok(Batch(results))
}

impl Batch {
    /// Skip stale accounts individually, then commit the remaining rotations in one write.
    pub(crate) fn apply(
        self,
        accounts: &mut Accounts<impl AccountRepository>,
    ) -> Result<Summary, EditError> {
        let mut edits = Vec::new();
        let mut summary = Summary::default();
        for (snapshot, status) in self.0 {
            if !accounts.current(snapshot.key) {
                summary.failures.push(PushError::Stale.to_string());
                continue;
            }
            match status {
                Ok(()) => summary.registered += 1,
                Err(err) => summary
                    .failures
                    .push(format!("{} — {err}", snapshot.account.name)),
            }
            edits.push(snapshot);
        }
        if !edits.is_empty() {
            accounts.update_many(edits)?;
        }
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake;
    impl SessionApi for Fake {
        async fn mint(
            &self,
            cookies: &mut HashMap<String, String>,
            sso_expires: &mut Option<i64>,
        ) -> Result<Option<String>> {
            cookies.insert("ssid".into(), "rotated".into());
            *sso_expires = Some(4_102_444_800);
            Ok(Some("new".into()))
        }
    }
    impl PushRegistrar for Fake {
        async fn register(&self, token: &str, _: &str) -> Result<()> {
            assert_eq!(token, "new");
            anyhow::bail!("registration rejected")
        }
    }

    #[tokio::test]
    async fn reports_partial_failure_without_losing_rotation() {
        let mut a = Account::new("test", "A");
        assert_eq!(
            repair(&Fake, &mut a, "device").await,
            Err(PushError::NoSession)
        );
        a.sso = Some(HashMap::from([("ssid".into(), "old".into())]));
        assert_eq!(
            repair(&Fake, &mut a, "device").await,
            Err(PushError::Registration)
        );
        assert_eq!(a.access_token.as_deref(), Some("new"));
        assert_eq!(a.sso.as_ref().unwrap()["ssid"], "rotated");
    }

    #[tokio::test]
    async fn batch_skips_deleted_rows_and_saves_other_rotations_even_on_failure() {
        use crate::core::storage::AppStorage;
        let dir = tempfile::tempdir().unwrap();
        let store = AppStorage::from_dir(dir.path().into());
        let mut accounts = Accounts::new(store.open_vault().unwrap());
        for (name, seed) in [("one", "A"), ("two", "B")] {
            let mut a = Account::new(name, seed);
            a.sso = Some(HashMap::from([("ssid".into(), "old".into())]));
            accounts.add(a).unwrap();
        }
        let work = (0..2)
            .map(|i| accounts.snapshot(accounts.key(i)).unwrap())
            .collect();
        let batch = repair_batch(&Fake, work, async { Some("device".into()) })
            .await
            .unwrap();
        accounts.remove(accounts.key(0)).unwrap();
        let summary = batch.apply(&mut accounts).unwrap();
        assert_eq!(summary.registered, 0);
        assert_eq!(summary.failures.len(), 2);
        let saved = store.load_accounts().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "two");
        assert_eq!(saved[0].access_token.as_deref(), Some("new"));
    }
}
