use std::collections::HashMap;

use anyhow::Result;

use crate::core::models::Account;
use crate::net::riot_api::{RiotApiClient, is_valid_jwt};

pub(crate) trait SessionApi {
    async fn mint(
        &self,
        cookies: &mut HashMap<String, String>,
        sso_expires: &mut Option<i64>,
    ) -> Result<Option<String>>;
}

impl SessionApi for RiotApiClient {
    async fn mint(
        &self,
        cookies: &mut HashMap<String, String>,
        sso_expires: &mut Option<i64>,
    ) -> Result<Option<String>> {
        self.mint_access_token(cookies, sso_expires).await
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SessionError {
    #[error("The saved session has expired. Refresh the session and retry.")]
    Expired,
    #[error("Could not contact the session service. Try again later.")]
    Unavailable,
}

/// Apply rotation to the working copy only on success. Callers commit the copy even
/// if a subsequent QR lookup or device registration fails.
pub(crate) async fn access_token<'a>(
    api: &impl SessionApi,
    account: &'a mut Account,
) -> Result<&'a str, SessionError> {
    let mut failure = SessionError::Expired;
    if account.has_sso()
        && let Some(mut cookies) = account.sso.clone()
    {
        let mut expires = account.sso_expires;
        match api.mint(&mut cookies, &mut expires).await {
            Ok(Some(fresh)) => {
                account.sso = Some(cookies);
                account.sso_expires = expires;
                return Ok(account.access_token.insert(fresh));
            }
            Ok(None) => {}
            Err(_) => {
                tracing::warn!("Session refresh request failed");
                failure = SessionError::Unavailable;
            }
        }
    }
    account
        .access_token
        .as_deref()
        .filter(|t| is_valid_jwt(t))
        .ok_or(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Offline;
    impl SessionApi for Offline {
        async fn mint(
            &self,
            cookies: &mut HashMap<String, String>,
            sso_expires: &mut Option<i64>,
        ) -> Result<Option<String>> {
            cookies.clear();
            *sso_expires = None;
            anyhow::bail!("offline")
        }
    }

    #[tokio::test]
    async fn transient_failure_keeps_cookies_and_uses_only_valid_cache() {
        let mut a = Account::new("test", "A");
        a.sso = Some(HashMap::from([("ssid".into(), "old".into())]));
        a.access_token = Some("invalid".into());
        assert_eq!(
            access_token(&Offline, &mut a).await,
            Err(SessionError::Unavailable)
        );
        assert!(a.has_sso());
        a.access_token = Some("a.eyJleHAiOjQxMDI0NDQ4MDB9.b".into());
        assert!(access_token(&Offline, &mut a).await.is_ok());
        assert!(a.has_sso());
    }
}
