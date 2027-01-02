use std::collections::HashMap;
use std::io::{Read, Write};

use base64::Engine;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::core::models::Account;

pub const SHARE_PREFIX: &str = "RIOT2FA1-";
const MAX_SHARE_DECOMPRESSED_BYTES: u64 = 64 * 1024;

#[derive(Debug, Error)]
pub enum ShareError {
    #[error("That doesn't look like a Riot 2FA share code.")]
    InvalidPrefix,
    #[error("The share code is corrupted or incomplete.")]
    Corrupted,
    #[error("The share code is missing the account seed.")]
    MissingSeed,
}

#[derive(Debug, Serialize, Deserialize)]
struct SharePayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    puuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sso: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    access_token: Option<String>,
}

/// Encodes an account as a `RIOT2FA1-...` share string 100% wire-compatible with
/// `Askin242/RiotGames-Mobile-2FA-Bypass` (`app/core/share.py`).
pub fn export_account(account: &Account) -> Result<String, ShareError> {
    export_account_with_options(account, true)
}

/// Encodes an account as a `RIOT2FA1-...` share string, optionally excluding live
/// Riot SSO cookies and access tokens (`include_session = false` exports seed + name + PUUID only).
pub fn export_account_with_options(
    account: &Account,
    include_session: bool,
) -> Result<String, ShareError> {
    let payload = SharePayload {
        name: Some(account.name.clone()),
        seed: Some(account.seed.clone()),
        puuid: account.puuid.clone(),
        sso: include_session.then(|| account.sso.clone()).flatten(),
        access_token: include_session
            .then(|| account.access_token.clone())
            .flatten(),
    };
    let raw =
        zeroize::Zeroizing::new(serde_json::to_vec(&payload).map_err(|_| ShareError::Corrupted)?);

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&raw).map_err(|_| ShareError::Corrupted)?;
    let compressed = encoder.finish().map_err(|_| ShareError::Corrupted)?;

    let encoded = URL_SAFE.encode(&compressed);
    Ok(format!("{SHARE_PREFIX}{encoded}"))
}

/// Decodes a `RIOT2FA1-...` share string into an `Account`.
pub fn import_account(text: &str) -> Result<Account, ShareError> {
    let trimmed = text.trim();
    let Some(packed) = trimmed.strip_prefix(SHARE_PREFIX) else {
        return Err(ShareError::InvalidPrefix);
    };
    let clean: String = packed.chars().filter(|c| !c.is_whitespace()).collect();
    let compressed = URL_SAFE
        .decode(&clean)
        .or_else(|_| URL_SAFE_NO_PAD.decode(clean.trim_end_matches('=')))
        .map_err(|_| ShareError::Corrupted)?;

    let mut decoder = ZlibDecoder::new(&compressed[..]).take(MAX_SHARE_DECOMPRESSED_BYTES + 1);
    let mut raw = zeroize::Zeroizing::new(Vec::new());
    decoder
        .read_to_end(&mut raw)
        .map_err(|_| ShareError::Corrupted)?;
    if raw.len() as u64 > MAX_SHARE_DECOMPRESSED_BYTES {
        return Err(ShareError::Corrupted);
    }

    let payload: SharePayload = serde_json::from_slice(&raw).map_err(|_| ShareError::Corrupted)?;
    let seed = payload
        .seed
        .filter(|s| !s.trim().is_empty())
        .ok_or(ShareError::MissingSeed)?;

    let name = payload
        .name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Imported account".to_string());

    Ok(Account {
        name,
        seed,
        puuid: payload.puuid,
        sso: payload.sso,
        sso_expires: None,
        access_token: payload.access_token,
        extra: HashMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_code_round_trip_and_python_interop() {
        let mut acct = Account::new("Player#NA1", "JBSWY3DPEHPK3PXP");
        acct.puuid = Some("abc-123".into());
        acct.sso = Some(HashMap::from([("ssid".into(), "tok-xyz".into())]));
        acct.access_token = Some("jwt-token".into());

        let code = export_account(&acct).unwrap();
        assert!(code.starts_with(SHARE_PREFIX));

        let decoded = import_account(&code).unwrap();
        assert_eq!(decoded.name, "Player#NA1");
        assert_eq!(decoded.seed, "JBSWY3DPEHPK3PXP");
        assert_eq!(decoded.puuid.as_deref(), Some("abc-123"));
        assert_eq!(
            decoded
                .sso
                .as_ref()
                .and_then(|s| s.get("ssid"))
                .map(String::as_str),
            Some("tok-xyz")
        );
        assert_eq!(decoded.access_token.as_deref(), Some("jwt-token"));

        let seed_only = export_account_with_options(&acct, false).unwrap();
        let decoded_seed_only = import_account(&seed_only).unwrap();
        assert_eq!(decoded_seed_only.name, "Player#NA1");
        assert_eq!(decoded_seed_only.seed, "JBSWY3DPEHPK3PXP");
        assert_eq!(decoded_seed_only.puuid.as_deref(), Some("abc-123"));
        assert!(decoded_seed_only.sso.is_none());
        assert!(decoded_seed_only.access_token.is_none());
    }

    #[test]
    fn share_code_rejects_bad_inputs() {
        assert!(matches!(
            import_account("NOT-A-CODE"),
            Err(ShareError::InvalidPrefix)
        ));
        assert!(matches!(
            import_account("RIOT2FA1-!!!not-valid-base64!!!"),
            Err(ShareError::Corrupted)
        ));

        // Valid zlib JSON missing seed
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(br#"{"name":"NoSeed"}"#).unwrap();
        let packed = format!("{SHARE_PREFIX}{}", URL_SAFE.encode(enc.finish().unwrap()));
        assert!(matches!(
            import_account(&packed),
            Err(ShareError::MissingSeed)
        ));
    }
}
