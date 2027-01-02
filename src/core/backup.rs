//! Portable passphrase-encrypted vault backups (`.r2fabak`) using Argon2id + AES-256-GCM,
//! plus unencrypted Riot2FA-compatible JSON folder export for switching apps without lock-in.

use std::fs;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::core::models::{Account, FcmCredentials};
use crate::core::storage::{MAX_PERSISTENT_IDS, atomic_write};
use crate::version::VERSION;

pub const BACKUP_FORMAT: &str = "riotmobile-2fa-rs-backup";
pub const BACKUP_VERSION: u32 = 1;
pub const BACKUP_EXTENSION: &str = "r2fabak";
pub const MIN_PASSPHRASE_CHARS: usize = 8;

const DEFAULT_M_KIB: u32 = 65_536; // 64 MiB
const DEFAULT_T_COST: u32 = 3;
const DEFAULT_P_COST: u32 = 1;

// Upper bounds when decrypting untrusted files so crafted headers cannot DoS memory/CPU.
const MIN_M_KIB: u32 = 8_192;
const MAX_M_KIB: u32 = 262_144; // 256 MiB
const MAX_T_COST: u32 = 10;
const MAX_P_COST: u32 = 8;
const MAX_BACKUP_FILE_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum BackupError {
    #[error("Passphrase must be at least {MIN_PASSPHRASE_CHARS} characters.")]
    WeakPassphrase,
    #[error("The backup file is too large or unreadable.")]
    Io(String),
    #[error("That file is not a valid RiotMobile-2FA-RS encrypted backup.")]
    InvalidFormat,
    #[error("This backup uses an unsupported format or KDF configuration.")]
    UnsupportedParameters,
    #[error("Incorrect passphrase or corrupted backup file.")]
    DecryptFailed,
    #[error("Failed to encrypt the backup.")]
    EncryptFailed,
}

#[derive(Serialize, Deserialize)]
struct EncryptedBackupEnvelope {
    format: String,
    version: u32,
    kdf: KdfParams,
    cipher: String,
    nonce: String,
    ciphertext: String,
}

#[derive(Serialize, Deserialize)]
struct KdfParams {
    alg: String,
    m_kib: u32,
    t: u32,
    p: u32,
    salt: String,
}

#[derive(Serialize, Deserialize)]
struct BackupPayload {
    exported_at: String,
    app_version: String,
    include_sessions: bool,
    accounts: Vec<Account>,
}

/// Returns clones of `accounts` with live Riot sessions (`sso`, `sso_expires`, `access_token`)
/// removed while preserving order, names, seeds, and Riot PUUIDs.
pub fn strip_sessions(accounts: &[Account]) -> Vec<Account> {
    accounts
        .iter()
        .map(|a| {
            let mut clean = a.clone();
            clean.sso = None;
            clean.sso_expires = None;
            clean.access_token = None;
            clean
        })
        .collect()
}

/// Returns a single cloned account with live Riot session credentials stripped.
pub fn strip_account_session(account: &Account) -> Account {
    let mut clean = account.clone();
    clean.sso = None;
    clean.sso_expires = None;
    clean.access_token = None;
    clean
}

fn canonical_aad(env: &EncryptedBackupEnvelope) -> Vec<u8> {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{}",
        env.format,
        env.version,
        env.kdf.alg,
        env.kdf.m_kib,
        env.kdf.t,
        env.kdf.p,
        env.kdf.salt,
        env.cipher,
        env.nonce
    )
    .into_bytes()
}

fn derive_key(
    passphrase: &str,
    salt: &[u8],
    m_kib: u32,
    t: u32,
    p: u32,
) -> Result<Zeroizing<[u8; 32]>, BackupError> {
    let params =
        Params::new(m_kib, t, p, Some(32)).map_err(|_| BackupError::UnsupportedParameters)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut key[..])
        .map_err(|_| BackupError::EncryptFailed)?;
    Ok(key)
}

/// Encrypts `accounts` into a portable JSON-wrapped `.r2fabak` byte payload.
pub fn export_encrypted_backup(
    accounts: &[Account],
    passphrase: &str,
    include_sessions: bool,
) -> Result<Vec<u8>, BackupError> {
    export_encrypted_backup_with_kdf(
        accounts,
        passphrase,
        include_sessions,
        DEFAULT_M_KIB,
        DEFAULT_T_COST,
        DEFAULT_P_COST,
    )
}

fn export_encrypted_backup_with_kdf(
    accounts: &[Account],
    passphrase: &str,
    include_sessions: bool,
    m_kib: u32,
    t: u32,
    p: u32,
) -> Result<Vec<u8>, BackupError> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(BackupError::WeakPassphrase);
    }

    let exported_accounts = if include_sessions {
        accounts.to_vec()
    } else {
        strip_sessions(accounts)
    };
    let payload = BackupPayload {
        exported_at: Utc::now().to_rfc3339(),
        app_version: VERSION.to_string(),
        include_sessions,
        accounts: exported_accounts,
    };
    let plaintext =
        Zeroizing::new(serde_json::to_vec(&payload).map_err(|_| BackupError::EncryptFailed)?);

    let mut salt = [0u8; 16];
    let mut nonce_bytes = [0u8; 12];
    rand::fill(&mut salt);
    rand::fill(&mut nonce_bytes);

    let key = derive_key(passphrase, &salt, m_kib, t, p)?;
    let cipher = Aes256Gcm::new_from_slice(&key[..]).map_err(|_| BackupError::EncryptFailed)?;

    let mut envelope = EncryptedBackupEnvelope {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        kdf: KdfParams {
            alg: "argon2id".to_string(),
            m_kib,
            t,
            p,
            salt: STANDARD.encode(salt),
        },
        cipher: "aes-256-gcm".to_string(),
        nonce: STANDARD.encode(nonce_bytes),
        ciphertext: String::new(),
    };

    let aad = canonical_aad(&envelope);
    let nonce = Nonce::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: &plaintext[..],
                aad: &aad,
            },
        )
        .map_err(|_| BackupError::EncryptFailed)?;

    envelope.ciphertext = STANDARD.encode(ciphertext);
    serde_json::to_vec_pretty(&envelope).map_err(|_| BackupError::EncryptFailed)
}

/// Checks cheaply whether raw bytes look like an encrypted `.r2fabak` envelope.
pub fn is_encrypted_backup_bytes(raw: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw) else {
        return false;
    };
    val.get("format").and_then(|v| v.as_str()) == Some(BACKUP_FORMAT)
}

/// Returns `true` if `path` is a `.r2fabak` file or contains an encrypted backup envelope.
pub fn is_encrypted_backup_file(path: &Path) -> bool {
    if path.is_dir() {
        return false;
    }
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(BACKUP_EXTENSION))
    {
        return true;
    }
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() > MAX_BACKUP_FILE_BYTES {
        return false;
    }
    fs::read(path).is_ok_and(|bytes| is_encrypted_backup_bytes(&bytes))
}

/// Decrypts and authenticates a `.r2fabak` byte payload with `passphrase`.
pub fn decrypt_encrypted_backup(raw: &[u8], passphrase: &str) -> Result<Vec<Account>, BackupError> {
    if raw.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err(BackupError::Io("file exceeds maximum backup size".into()));
    }
    let envelope: EncryptedBackupEnvelope =
        serde_json::from_slice(raw).map_err(|_| BackupError::InvalidFormat)?;
    if envelope.format != BACKUP_FORMAT {
        return Err(BackupError::InvalidFormat);
    }
    if envelope.version != BACKUP_VERSION
        || envelope.kdf.alg != "argon2id"
        || envelope.cipher != "aes-256-gcm"
    {
        return Err(BackupError::UnsupportedParameters);
    }
    if !(MIN_M_KIB..=MAX_M_KIB).contains(&envelope.kdf.m_kib)
        || !(1..=MAX_T_COST).contains(&envelope.kdf.t)
        || !(1..=MAX_P_COST).contains(&envelope.kdf.p)
    {
        return Err(BackupError::UnsupportedParameters);
    }

    let salt = STANDARD
        .decode(envelope.kdf.salt.trim())
        .map_err(|_| BackupError::InvalidFormat)?;
    if salt.len() < 8 || salt.len() > 64 {
        return Err(BackupError::InvalidFormat);
    }
    let nonce_bytes = STANDARD
        .decode(envelope.nonce.trim())
        .map_err(|_| BackupError::InvalidFormat)?;
    if nonce_bytes.len() != 12 {
        return Err(BackupError::InvalidFormat);
    }
    let ciphertext = STANDARD
        .decode(envelope.ciphertext.trim())
        .map_err(|_| BackupError::InvalidFormat)?;

    let key = derive_key(
        passphrase,
        &salt,
        envelope.kdf.m_kib,
        envelope.kdf.t,
        envelope.kdf.p,
    )?;
    let cipher = Aes256Gcm::new_from_slice(&key[..]).map_err(|_| BackupError::DecryptFailed)?;
    let aad = canonical_aad(&envelope);
    let nonce = Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| BackupError::InvalidFormat)?;
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| BackupError::DecryptFailed)?,
    );

    let payload: BackupPayload =
        serde_json::from_slice(&plaintext).map_err(|_| BackupError::DecryptFailed)?;
    Ok(payload.accounts)
}

/// Encrypts `accounts` and writes the `.r2fabak` file atomically to `path`.
pub fn write_encrypted_backup(
    path: &Path,
    accounts: &[Account],
    passphrase: &str,
    include_sessions: bool,
) -> Result<(), BackupError> {
    let bytes = export_encrypted_backup(accounts, passphrase, include_sessions)?;
    atomic_write(path, &bytes).map_err(|e| BackupError::Io(e.to_string()))
}

/// Reads and decrypts a `.r2fabak` file from disk.
pub fn read_encrypted_backup_file(
    path: &Path,
    passphrase: &str,
) -> Result<Vec<Account>, BackupError> {
    let meta = fs::metadata(path).map_err(|e| BackupError::Io(e.to_string()))?;
    if meta.len() > MAX_BACKUP_FILE_BYTES {
        return Err(BackupError::Io("backup file is too large".into()));
    }
    let raw = fs::read(path).map_err(|e| BackupError::Io(e.to_string()))?;
    decrypt_encrypted_backup(&raw, passphrase)
}

#[derive(Debug, Clone)]
pub struct Riot2faExportSummary {
    pub accounts_path: PathBuf,
    pub exported_fcm: bool,
    pub account_count: usize,
}

/// Exports unencrypted JSON files compatible with `Askin242/RiotGames-Mobile-2FA-Bypass`
/// (`accounts.json` and optionally `fcm_credentials.json` + `fcm_persistent_ids.json`).
pub fn export_riot2fa_dir(
    dir: &Path,
    accounts: &[Account],
    fcm: Option<(&FcmCredentials, &[String])>,
) -> anyhow::Result<Riot2faExportSummary> {
    let accounts_path = dir.join("accounts.json");
    let accounts_json = Zeroizing::new(serde_json::to_vec_pretty(accounts)?);
    atomic_write(&accounts_path, &accounts_json)?;

    let mut exported_fcm = false;
    if let Some((creds, pids)) = fcm {
        let creds_json = Zeroizing::new(serde_json::to_vec_pretty(creds)?);
        atomic_write(&dir.join("fcm_credentials.json"), &creds_json)?;

        let start = pids.len().saturating_sub(MAX_PERSISTENT_IDS);
        let pids_json = serde_json::to_vec(&pids[start..])?;
        atomic_write(&dir.join("fcm_persistent_ids.json"), &pids_json)?;
        exported_fcm = true;
    }

    Ok(Riot2faExportSummary {
        accounts_path,
        exported_fcm,
        account_count: accounts.len(),
    })
}

/// Suggested dated backup filename (`riot2fa-backup-YYYY-MM-DD.r2fabak`).
pub fn default_backup_filename() -> String {
    format!(
        "riot2fa-backup-{}.{}",
        Utc::now().format("%Y-%m-%d"),
        BACKUP_EXTENSION
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::legacy_import::inspect_legacy_source;
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn sample_accounts() -> Vec<Account> {
        let mut main = Account::new("Player#NA1", "JBSWY3DPEHPK3PXP");
        main.puuid = Some("puuid-main".into());
        main.sso = Some(HashMap::from([("ssid".into(), "secret-ssid".into())]));
        main.sso_expires = Some(1_900_000_000);
        main.access_token = Some("jwt-token".into());

        let alt = Account::new("Smurf#EUW", "MZXW6YTBOI");
        vec![main, alt]
    }

    #[test]
    fn encrypted_backup_round_trip_with_and_without_sessions() {
        let accounts = sample_accounts();
        // Use fast test KDF params within valid decrypt bounds.
        let with_sessions =
            export_encrypted_backup_with_kdf(&accounts, "correct-horse-battery", true, 8_192, 1, 1)
                .unwrap();
        assert!(is_encrypted_backup_bytes(&with_sessions));
        assert!(!String::from_utf8_lossy(&with_sessions).contains("JBSWY3DPEHPK3PXP"));
        assert!(!String::from_utf8_lossy(&with_sessions).contains("secret-ssid"));

        let restored = decrypt_encrypted_backup(&with_sessions, "correct-horse-battery").unwrap();
        assert_eq!(restored, accounts);

        let seeds_only = export_encrypted_backup_with_kdf(
            &accounts,
            "correct-horse-battery",
            false,
            8_192,
            1,
            1,
        )
        .unwrap();
        let restored_seeds =
            decrypt_encrypted_backup(&seeds_only, "correct-horse-battery").unwrap();
        assert_eq!(restored_seeds.len(), 2);
        assert_eq!(restored_seeds[0].name, "Player#NA1");
        assert_eq!(restored_seeds[0].seed, "JBSWY3DPEHPK3PXP");
        assert_eq!(restored_seeds[0].puuid.as_deref(), Some("puuid-main"));
        assert!(restored_seeds[0].sso.is_none());
        assert!(restored_seeds[0].sso_expires.is_none());
        assert!(restored_seeds[0].access_token.is_none());
    }

    #[test]
    fn encrypted_backup_rejects_wrong_passphrase_tampering_and_bad_kdf() {
        let accounts = sample_accounts();
        assert!(matches!(
            export_encrypted_backup_with_kdf(&accounts, "short", false, 8_192, 1, 1),
            Err(BackupError::WeakPassphrase)
        ));

        let raw =
            export_encrypted_backup_with_kdf(&accounts, "strong-passphrase-123", true, 8_192, 1, 1)
                .unwrap();

        assert!(matches!(
            decrypt_encrypted_backup(&raw, "wrong-passphrase-123"),
            Err(BackupError::DecryptFailed)
        ));

        // Tampering an authenticated header field (t cost) must fail AEAD verification.
        let mut json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        json["kdf"]["t"] = serde_json::json!(2);
        let tampered_header = serde_json::to_vec(&json).unwrap();
        assert!(matches!(
            decrypt_encrypted_backup(&tampered_header, "strong-passphrase-123"),
            Err(BackupError::DecryptFailed)
        ));

        // Excessive memory parameter must be rejected before running Argon2.
        let mut dos_json: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        dos_json["kdf"]["m_kib"] = serde_json::json!(10_000_000);
        let dos_raw = serde_json::to_vec(&dos_json).unwrap();
        assert!(matches!(
            decrypt_encrypted_backup(&dos_raw, "strong-passphrase-123"),
            Err(BackupError::UnsupportedParameters)
        ));
    }

    #[test]
    fn riot2fa_json_export_round_trips_through_legacy_inspector() {
        let dir = TempDir::new().unwrap();
        let accounts = sample_accounts();
        let creds: FcmCredentials = serde_json::from_value(serde_json::json!({
            "gcm": {"token":"t", "app_id":"a", "android_id":"1", "security_token":"2"},
            "keys": {"public":"pub", "private":"priv", "secret":"sec"},
            "fcm": {"registration":{"token":"fcm-tok"}}
        }))
        .unwrap();
        let pids = vec!["pid-1".to_string(), "pid-2".to_string()];

        let summary = export_riot2fa_dir(dir.path(), &accounts, Some((&creds, &pids))).unwrap();
        assert!(summary.exported_fcm);
        assert_eq!(summary.account_count, 2);

        let inspected = inspect_legacy_source(dir.path()).unwrap();
        assert_eq!(inspected.accounts, accounts);
        assert_eq!(inspected.fcm_credentials.unwrap().fcm_token(), "fcm-tok");
        assert_eq!(inspected.persistent_ids, pids);
    }
}
