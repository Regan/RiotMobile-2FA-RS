use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use super::accounts::{AccountKey, Snapshot};
use super::push::{PushError, register_device};
use super::session::access_token;
use crate::core::models::Account;
use crate::core::storage::AppStorage;
use crate::net::fcm::FcmServiceHandle;
use crate::net::login_cdp::capture_riot_login;
use crate::net::riot_api::{
    RiotApiClient, is_email_mfa_enabled, puuid_from_user, riot_id_from_user,
};

#[derive(Debug, thiserror::Error)]
pub(crate) enum LoginError {
    #[error("Login cancelled")]
    Cancelled,
    #[error("The browser session could not be read. Please sign in again.")]
    MissingSession,
    #[error("Could not verify which account signed in. Your saved session was left unchanged.")]
    UnknownIdentity,
    #[error(
        "This Riot account is already saved. Use Refresh Session (Login) on its card to keep the existing seed."
    )]
    Duplicate,
    #[error(
        "You signed into {actual}, which does not match {expected}. Your saved session was left unchanged."
    )]
    Mismatch { expected: String, actual: String },
    #[error(
        "Enable email-based multi-factor authentication at account.riotgames.com before adding this account."
    )]
    EmailMfaRequired,
    #[error(transparent)]
    Request(#[from] anyhow::Error),
}

pub(crate) struct PreparedLogin {
    key: Option<AccountKey>,
    account: Account,
    cookies: HashMap<String, String>,
    csrf: String,
}

pub(crate) struct LoginResult {
    pub key: Option<AccountKey>,
    pub account: Account,
    pub staged: bool,
}

fn check_identity(
    account: Option<&Account>,
    name: &str,
    id: Option<&str>,
    saved: &HashSet<String>,
) -> Result<(), LoginError> {
    let actual = id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or(LoginError::UnknownIdentity)?;
    if let Some(account) = account
        && let Some(expected) = account.riot_id_key()
    {
        if actual != expected {
            return Err(LoginError::Mismatch {
                expected: account.name.clone(),
                actual: name.into(),
            });
        }
    } else if saved.contains(actual) {
        return Err(LoginError::Duplicate);
    }
    Ok(())
}

pub(crate) async fn prepare_login(
    api: RiotApiClient,
    browser: Option<String>,
    target: Option<Snapshot>,
    saved: HashSet<String>,
    cancelled: Arc<AtomicBool>,
) -> Result<PreparedLogin, LoginError> {
    let session = capture_riot_login(
        browser.as_deref(),
        cancelled.clone(),
        Duration::from_secs(600),
    )
    .await?
    .ok_or(LoginError::Cancelled)?;
    if session.cookies.is_empty() {
        return Err(LoginError::MissingSession);
    }
    let csrf = match api.fetch_new_csrf_token(&session.cookies).await {
        Ok(csrf) => csrf,
        Err(_) => session
            .csrf
            .filter(|s| !s.is_empty())
            .ok_or(LoginError::MissingSession)?,
    };
    if cancelled.load(Ordering::Acquire) {
        return Err(LoginError::Cancelled);
    }
    let (name, id) = match api.fetch_account_user(&session.cookies, &csrf).await {
        Ok(user) => (riot_id_from_user(&user), puuid_from_user(&user)),
        Err(_) => ("Unknown".into(), None),
    };

    // Check before enabling MFA, including when binding a seed-only card.
    check_identity(
        target.as_ref().map(|s| &s.account),
        &name,
        id.as_deref(),
        &saved,
    )?;

    // A refresh never enables MFA or replaces the local seed. A failed lookup
    // cannot stand in for proof that this was the requested account.
    let (key, mut account) = match target {
        Some(Snapshot { key, mut account }) => {
            if Account::is_generic_name(&account.name) && !Account::is_generic_name(&name) {
                account.name = name;
            }
            (Some(key), account)
        }
        None => {
            if cancelled.load(Ordering::Acquire) {
                return Err(LoginError::Cancelled);
            }
            let factors = api.fetch_mfa_factors(&session.cookies, &csrf).await?;
            if !is_email_mfa_enabled(&factors) {
                return Err(LoginError::EmailMfaRequired);
            }
            (None, Account::new(name, ""))
        }
    };

    account.puuid = id;
    account.sso = (!session.sso.is_empty()).then_some(session.sso);
    account.sso_expires = session.sso_expires;
    // Never fall back to the previous browser session.
    account.access_token = None;
    Ok(PreparedLogin {
        key,
        account,
        cookies: session.cookies,
        csrf,
    })
}

impl PreparedLogin {
    // The UI has accepted the result and disabled cancellation at this point.
    pub(crate) async fn commit(
        self,
        api: RiotApiClient,
        storage: AppStorage,
    ) -> Result<LoginResult, LoginError> {
        let Self {
            key,
            mut account,
            cookies,
            csrf,
        } = self;
        let mut staged = false;
        if key.is_none() {
            account.seed = api.enable_mfa(&cookies, &csrf).await?;
            // Even if staging fails, hand the original back for a direct vault write and retry.
            staged = storage.stage_enrollment(&account).is_ok();
        }
        Ok(LoginResult {
            key,
            account,
            staged,
        })
    }
}

/// Only called with a snapshot of an account already committed to the vault.
pub(crate) async fn finish_login(
    api: RiotApiClient,
    fcm: FcmServiceHandle,
    snapshot: Snapshot,
    verify: bool,
) -> (Snapshot, bool, Result<(), PushError>) {
    let Snapshot { key, mut account } = snapshot;
    let token = access_token(&api, &mut account).await.map(|t| t.to_owned());
    let verification_failed = if verify {
        match &token {
            Ok(token) => api.verify_mfa(token, &account.seed).await.is_err(),
            Err(_) => true,
        }
    } else {
        false
    };
    let push = match (&account.puuid, token) {
        (None, _) => Err(PushError::MissingId),
        (_, Err(e)) => Err(PushError::Session(e)),
        (Some(_), Ok(token)) => match fcm.wait_for_token(Duration::from_secs(30)).await {
            Some(device) => register_device(&api, &token, &device).await,
            None => Err(PushError::NotReady),
        },
    };
    (Snapshot { key, account }, verification_failed, push)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enrollment_and_binding_require_a_unique_verified_identity() {
        let saved = HashSet::from(["known".into()]);
        let mut manual = Account::new("same name", "A");
        for target in [None, Some(&manual)] {
            assert!(matches!(
                check_identity(target, "same name", None, &saved),
                Err(LoginError::UnknownIdentity)
            ));
            assert!(matches!(
                check_identity(target, "other", Some("known"), &saved),
                Err(LoginError::Duplicate)
            ));
            assert!(check_identity(target, "same name", Some("new"), &saved).is_ok());
        }
        manual.puuid = Some("known".into());
        assert!(check_identity(Some(&manual), "other", Some("known"), &saved).is_ok());
    }

    #[test]
    fn failed_account_lookup_is_not_a_match() {
        let mut account = Account::new("expected", "A");
        account.puuid = Some("known".into());
        assert!(matches!(
            check_identity(Some(&account), "unknown", None, &HashSet::new()),
            Err(LoginError::UnknownIdentity)
        ));
        assert!(matches!(
            check_identity(Some(&account), "other", Some("wrong"), &HashSet::new()),
            Err(LoginError::Mismatch { .. })
        ));
        assert!(check_identity(Some(&account), "renamed", Some("known"), &HashSet::new()).is_ok());
    }
}
