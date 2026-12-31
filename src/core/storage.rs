use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use zeroize::Zeroizing;

use crate::core::dpapi;
use crate::core::models::{Account, AppSettings, FcmCredentials};

pub const MAX_PERSISTENT_IDS: usize = 256;

#[derive(Debug, Clone)]
pub struct AppStorage {
    base_dir: PathBuf,
}

impl AppStorage {
    pub fn new_default() -> Result<Self> {
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .context("APPDATA environment variable is not set")?;
        Ok(Self {
            base_dir: appdata.join("RiotMobile-2FA-RS"),
        })
    }

    pub fn from_dir(base_dir: PathBuf) -> Self {
        Self { base_dir }
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn accounts_path(&self) -> PathBuf {
        self.base_dir.join("accounts.dat")
    }

    pub fn fcm_credentials_path(&self) -> PathBuf {
        self.base_dir.join("fcm_credentials.dat")
    }

    pub fn persistent_ids_path(&self) -> PathBuf {
        self.base_dir.join("fcm_persistent_ids.json")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.base_dir.join("settings.json")
    }

    pub fn debug_log_path(&self) -> PathBuf {
        self.base_dir.join("debug.log")
    }

    pub fn has_accounts_vault(&self) -> bool {
        self.accounts_path().exists()
    }

    pub fn has_fcm_credentials(&self) -> bool {
        self.fcm_credentials_path().exists()
    }

    pub fn load_accounts(&self) -> Result<Vec<Account>> {
        let path = self.accounts_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read(&path)
            .with_context(|| format!("failed to read encrypted vault {}", path.display()))?;
        let plain = dpapi::unprotect(&raw)
            .with_context(|| format!("failed to decrypt vault {}", path.display()))?;
        let accounts: Vec<Account> =
            serde_json::from_slice(&plain).context("failed to parse decrypted accounts vault")?;
        Ok(accounts)
    }

    pub fn save_accounts(&self, accounts: &[Account]) -> Result<()> {
        let json = Zeroizing::new(
            serde_json::to_vec(accounts).context("failed to serialize accounts")?,
        );
        let encrypted = dpapi::protect(&json).context("failed to DPAPI-encrypt accounts")?;
        atomic_write(&self.accounts_path(), &encrypted)
    }

    pub fn load_fcm_credentials(&self) -> Result<Option<FcmCredentials>> {
        let path = self.fcm_credentials_path();
        if !path.exists() {
            return Ok(None);
        }
        let raw = fs::read(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let plain = dpapi::unprotect(&raw)
            .with_context(|| format!("failed to decrypt {}", path.display()))?;
        let creds: FcmCredentials =
            serde_json::from_slice(&plain).context("failed to parse decrypted FCM credentials")?;
        Ok(Some(creds))
    }

    pub fn save_fcm_credentials(&self, creds: &FcmCredentials) -> Result<()> {
        let json = Zeroizing::new(
            serde_json::to_vec(creds).context("failed to serialize FCM credentials")?,
        );
        let encrypted = dpapi::protect(&json).context("failed to DPAPI-encrypt FCM credentials")?;
        atomic_write(&self.fcm_credentials_path(), &encrypted)
    }

    pub fn load_persistent_ids(&self) -> Vec<String> {
        let path = self.persistent_ids_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default()
    }

    pub fn save_persistent_ids(&self, ids: &[String]) -> Result<()> {
        let start = ids.len().saturating_sub(MAX_PERSISTENT_IDS);
        let trimmed = &ids[start..];
        let json = serde_json::to_vec(trimmed).context("failed to serialize persistent IDs")?;
        atomic_write(&self.persistent_ids_path(), &json)
    }

    pub fn load_settings(&self) -> AppSettings {
        let path = self.settings_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return AppSettings::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let json = serde_json::to_vec_pretty(settings).context("failed to serialize settings")?;
        atomic_write(&self.settings_path(), &json)
    }
}

/// Writes `bytes` to a sibling temp file, fsyncs, and atomically replaces `target`.
pub fn atomic_write(target: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }

    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("vault");
    let tmp_name = format!(
        ".{file_name}.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = target.with_file_name(tmp_name);

    let write_res = (|| -> Result<()> {
        let mut file = File::create(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "failed to atomically replace {} from {}",
                target.display(),
                tmp_path.display()
            )
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::TempDir;

    #[test]
    fn encrypted_accounts_atomic_round_trip() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().to_path_buf());

        assert!(!storage.has_accounts_vault());
        assert!(storage.load_accounts().unwrap().is_empty());

        let mut acct = Account::new("Player#NA1", "JBSWY3DPEHPK3PXP");
        acct.puuid = Some("puuid-123".into());
        acct.sso = Some(HashMap::from([("ssid".into(), "secret-ssid".into())]));
        acct.sso_expires = Some(1_900_000_000);

        storage.save_accounts(&[acct.clone()]).unwrap();
        assert!(storage.has_accounts_vault());

        // Verify file on disk is NOT plaintext JSON
        let disk_bytes = fs::read(storage.accounts_path()).unwrap();
        assert!(disk_bytes.starts_with(dpapi::VAULT_MAGIC));
        assert!(!String::from_utf8_lossy(&disk_bytes).contains("JBSWY3DPEHPK3PXP"));

        let loaded = storage.load_accounts().unwrap();
        assert_eq!(loaded, vec![acct]);

        // Overwrite atomically
        storage.save_accounts(&[]).unwrap();
        assert!(storage.load_accounts().unwrap().is_empty());
    }

    #[test]
    fn persistent_ids_trimmed_to_256() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().to_path_buf());
        let ids: Vec<String> = (0..300).map(|i| format!("pid-{i}")).collect();
        storage.save_persistent_ids(&ids).unwrap();
        let loaded = storage.load_persistent_ids();
        assert_eq!(loaded.len(), MAX_PERSISTENT_IDS);
        assert_eq!(loaded.first().unwrap(), "pid-44");
        assert_eq!(loaded.last().unwrap(), "pid-299");
    }
}
