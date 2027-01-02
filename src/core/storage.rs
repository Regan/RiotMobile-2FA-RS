use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use zeroize::Zeroizing;

use crate::core::dpapi;
use crate::core::models::{Account, AppSettings, FcmCredentials};

pub const MAX_PERSISTENT_IDS: usize = 256;

#[derive(Debug, Clone)]
pub struct AppStorage {
    base_dir: PathBuf,
    history_lock: Arc<Mutex<()>>,
    credential_revision: Arc<Mutex<u64>>,
}

/// Only a successfully opened vault can replace the stored accounts.
/// Expose a read-only slice so an unsuccessful edit cannot leak into a later save.
pub struct AccountVault {
    path: PathBuf,
    accounts: Vec<Account>,
}

impl std::ops::Deref for AccountVault {
    type Target = [Account];

    fn deref(&self) -> &Self::Target {
        &self.accounts
    }
}

impl AccountVault {
    pub fn replace(&mut self, next: Vec<Account>) -> Result<()> {
        let json =
            Zeroizing::new(serde_json::to_vec(&next).context("failed to serialize accounts")?);
        let encrypted = dpapi::protect(&json).context("failed to DPAPI-encrypt accounts")?;
        self.commit(next, &encrypted)
    }

    fn commit(&mut self, next: Vec<Account>, encrypted: &[u8]) -> Result<()> {
        atomic_write(&self.path, encrypted)?;
        self.accounts = next;
        Ok(())
    }
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        // A broken link also reports NotFound. Never silently replace it.
        Err(err)
            if err.kind() == ErrorKind::NotFound
                && matches!(fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(err) => Err(err).with_context(|| format!("failed to read {}", path.display())),
    }
}

impl AppStorage {
    pub fn new_default() -> Result<Self> {
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .context("APPDATA environment variable is not set")?;
        Ok(Self::from_dir(appdata.join("RiotMobile-2FA-RS")))
    }

    pub fn from_dir(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            history_lock: Arc::default(),
            credential_revision: Arc::default(),
        }
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn accounts_path(&self) -> PathBuf {
        self.base_dir.join("accounts.dat")
    }

    fn pending_path(&self) -> PathBuf {
        self.base_dir.join("pending-enrollment.dat")
    }

    /// Write the newly issued seed before any verification or push requests.
    /// Never replace a previous enrollment that still needs recovery.
    pub(crate) fn stage_enrollment(&self, account: &Account) -> Result<()> {
        fs::create_dir_all(&self.base_dir)?;
        let plain = Zeroizing::new(serde_json::to_vec(account)?);
        let mut temp = tempfile::NamedTempFile::new_in(&self.base_dir)?;
        temp.write_all(&dpapi::protect(&plain)?)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(self.pending_path())
            .map_err(|e| e.error)?;
        Ok(())
    }

    pub(crate) fn pending_enrollment(&self) -> Result<Option<Account>> {
        let Some(raw) = read_optional(&self.pending_path())? else {
            return Ok(None);
        };
        let account: Account = serde_json::from_slice(&dpapi::unprotect(&raw)?)?;
        crate::core::auth_totp::decode_seed(&account.seed)?;
        anyhow::ensure!(
            account.riot_id_key().is_some(),
            "Missing pending account ID"
        );
        Ok(Some(account))
    }

    pub(crate) fn clear_pending_enrollment(&self) -> Result<()> {
        fs::remove_file(self.pending_path())?;
        Ok(())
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
        let Some(raw) = read_optional(&path)? else {
            return Ok(Vec::new());
        };
        let plain = dpapi::unprotect(&raw)
            .with_context(|| format!("failed to decrypt vault {}", path.display()))?;
        let mut accounts: Vec<Account> =
            serde_json::from_slice(&plain).context("failed to parse decrypted accounts vault")?;
        // Fold the old display grouping into manual order without writing on startup.
        if accounts.iter().any(|a| a.extra.contains_key("local_style")) {
            accounts.sort_by_key(|a| {
                !a.extra
                    .get("local_style")
                    .is_some_and(|style| style["favourite"] == true)
            });
            for account in &mut accounts {
                account.extra.remove("local_style");
            }
        }
        Ok(accounts)
    }

    pub fn open_vault(&self) -> Result<AccountVault> {
        Ok(AccountVault {
            path: self.accounts_path(),
            accounts: self.load_accounts()?,
        })
    }

    fn credential_revision(&self) -> Result<std::sync::MutexGuard<'_, u64>> {
        self.credential_revision
            .lock()
            .map_err(|_| anyhow::anyhow!("push credential lock unavailable"))
    }

    pub(crate) fn load_fcm_credentials(&self) -> Result<(u64, Option<FcmCredentials>)> {
        let revision = self.credential_revision()?;
        let path = self.fcm_credentials_path();
        let Some(raw) = read_optional(&path)? else {
            return Ok((*revision, None));
        };
        let plain = dpapi::unprotect(&raw)
            .with_context(|| format!("failed to decrypt {}", path.display()))?;
        let creds: FcmCredentials =
            serde_json::from_slice(&plain).context("failed to parse decrypted FCM credentials")?;
        Ok((*revision, Some(creds)))
    }

    pub fn save_fcm_credentials(&self, creds: &FcmCredentials) -> Result<()> {
        let mut revision = self.credential_revision()?;
        self.write_credentials(creds)?;
        *revision += 1;
        Ok(())
    }

    /// A registration started before migration must not overwrite the imported identity.
    pub(crate) fn finish_registration(
        &self,
        expected: u64,
        fresh: Option<&FcmCredentials>,
    ) -> Result<bool> {
        let mut revision = self.credential_revision()?;
        if *revision != expected {
            return Ok(false);
        }
        if let Some(creds) = fresh {
            self.write_credentials(creds)?;
            *revision += 1;
        }
        Ok(true)
    }

    fn write_credentials(&self, creds: &FcmCredentials) -> Result<()> {
        let json = Zeroizing::new(
            serde_json::to_vec(creds).context("failed to serialize FCM credentials")?,
        );
        let encrypted = dpapi::protect(&json).context("failed to DPAPI-encrypt FCM credentials")?;
        atomic_write(&self.fcm_credentials_path(), &encrypted)
    }

    pub fn load_persistent_ids(&self) -> Result<Vec<String>> {
        let Some(raw) = read_optional(&self.persistent_ids_path())? else {
            return Ok(Vec::new());
        };
        serde_json::from_slice(&raw).context("failed to read push history")
    }

    /// Serialize imports and listener writes across clones of the same storage.
    pub fn merge_persistent_ids(&self, incoming: &[String]) -> Result<Vec<String>> {
        let _guard = self
            .history_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("push history lock unavailable"))?;
        let existing = self.load_persistent_ids()?;
        let merged = union_persistent_ids(&existing, incoming);
        self.save_persistent_ids(&merged)?;
        Ok(merged)
    }

    fn save_persistent_ids(&self, ids: &[String]) -> Result<()> {
        let start = ids.len().saturating_sub(MAX_PERSISTENT_IDS);
        let trimmed = &ids[start..];
        let json = serde_json::to_vec(trimmed).context("failed to serialize persistent IDs")?;
        atomic_write(&self.persistent_ids_path(), &json)
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        let Some(raw) = read_optional(&self.settings_path())? else {
            return Ok(AppSettings::default());
        };
        serde_json::from_slice(&raw).context("failed to read settings.json")
    }

    pub fn update_settings(&self, edit: impl FnOnce(&mut AppSettings)) -> Result<AppSettings> {
        let mut settings = self.load_settings()?;
        edit(&mut settings);
        let json = serde_json::to_vec_pretty(&settings).context("failed to serialize settings")?;
        atomic_write(&self.settings_path(), &json)?;
        Ok(settings)
    }
}

/// Unions two `persistent_ids` lists (deduplicated, preserving order, capped at `MAX_PERSISTENT_IDS`).
pub fn union_persistent_ids(existing: &[String], incoming: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut merged = Vec::with_capacity(existing.len() + incoming.len());
    for id in existing.iter().chain(incoming.iter()) {
        if !id.is_empty() && seen.insert(id.clone()) {
            merged.push(id.clone());
        }
    }
    let start = merged.len().saturating_sub(MAX_PERSISTENT_IDS);
    merged[start..].to_vec()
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
    fn former_favourites_become_freely_movable_in_manual_order() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        let old = br#"[
            {"name":"one","seed":"A"},
            {"name":"two","seed":"B","local_style":{"favourite":true,"alias":"Alt"}},
            {"name":"three","seed":"C","local_style":{"favourite":true}}
        ]"#;
        let encrypted = dpapi::protect(old).unwrap();
        fs::write(storage.accounts_path(), &encrypted).unwrap();
        let mut book = crate::services::accounts::Accounts::new(storage.open_vault().unwrap());
        assert_eq!(fs::read(storage.accounts_path()).unwrap(), encrypted);
        assert_eq!(
            book.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["two", "three", "one"]
        );
        book.move_to(book.key(2), book.key(0)).unwrap();
        let saved = storage.load_accounts().unwrap();
        assert_eq!(
            saved.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        assert!(
            !serde_json::to_string(&saved)
                .unwrap()
                .contains("local_style")
        );
    }

    #[test]
    fn pending_enrollment_survives_restart_and_never_overwrites_another_seed() {
        let dir = tempfile::tempdir().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        let mut account = Account::new("pending", "JBSWY3DPEHPK3PXP");
        account.puuid = Some("id".into());
        storage.stage_enrollment(&account).unwrap();
        assert!(
            fs::read(storage.pending_path())
                .unwrap()
                .starts_with(dpapi::VAULT_MAGIC)
        );
        assert!(
            storage
                .stage_enrollment(&Account::new("other", "BA"))
                .is_err()
        );
        let restarted = AppStorage::from_dir(dir.path().into());
        assert_eq!(restarted.pending_enrollment().unwrap(), Some(account));
        restarted.clear_pending_enrollment().unwrap();
        assert!(restarted.pending_enrollment().unwrap().is_none());
    }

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

        let mut vault = storage.open_vault().unwrap();
        vault.replace(vec![acct.clone()]).unwrap();
        assert!(storage.has_accounts_vault());

        // Verify file on disk is NOT plaintext JSON
        let disk_bytes = fs::read(storage.accounts_path()).unwrap();
        assert!(disk_bytes.starts_with(dpapi::VAULT_MAGIC));
        assert!(!String::from_utf8_lossy(&disk_bytes).contains("JBSWY3DPEHPK3PXP"));

        let loaded = storage.load_accounts().unwrap();
        assert_eq!(loaded, vec![acct]);

        // Overwrite atomically
        vault.replace(Vec::new()).unwrap();
        assert!(storage.load_accounts().unwrap().is_empty());
    }

    #[test]
    fn missing_vault_is_empty_but_corruption_is_preserved() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        assert!(storage.open_vault().unwrap().is_empty());
        for raw in [b"".as_slice(), b"invalid vault"] {
            fs::write(storage.accounts_path(), raw).unwrap();
            assert!(storage.open_vault().is_err());
            assert_eq!(fs::read(storage.accounts_path()).unwrap(), raw);
        }
    }

    #[cfg(windows)]
    #[test]
    fn locked_vault_is_not_treated_as_a_new_installation() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        fs::write(storage.accounts_path(), b"existing vault").unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(0)
            .open(storage.accounts_path())
            .unwrap();
        let error = storage.open_vault().err().expect("read must fail");
        assert!(error.downcast_ref::<std::io::Error>().is_some());
        drop(lock);
        assert_eq!(
            fs::read(storage.accounts_path()).unwrap(),
            b"existing vault"
        );
    }

    #[cfg(windows)]
    #[test]
    fn failed_removal_preserves_memory_and_disk() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        let mut vault = storage.open_vault().unwrap();
        // Test the disk commit independently of the Windows profile's DPAPI keys.
        let original = b"original encrypted payload";
        vault
            .commit(vec![Account::new("Example", "dummy")], original)
            .unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let lock = File::options()
            .read(true)
            .share_mode(3)
            .open(storage.accounts_path())
            .unwrap();
        let replacement = b"replacement encrypted payload";
        assert!(vault.commit(Vec::new(), replacement).is_err());
        assert_eq!(vault[0].name, "Example");
        assert_eq!(fs::read(storage.accounts_path()).unwrap(), original);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        drop(lock);
        vault.commit(Vec::new(), replacement).unwrap();
        assert!(vault.is_empty());
        assert_eq!(fs::read(storage.accounts_path()).unwrap(), replacement);
    }

    #[test]
    fn settings_updates_preserve_other_fields_and_reject_corruption() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        fs::write(storage.settings_path(), br#"{"future":{"pref":42}}"#).unwrap();
        storage
            .update_settings(|s| s.tray_hint_shown = true)
            .unwrap();
        let saved = storage
            .update_settings(|s| s.legacy_import_dismissed = true)
            .unwrap();
        assert!(saved.tray_hint_shown && saved.legacy_import_dismissed);
        assert_eq!(storage.load_settings().unwrap().extra["future"]["pref"], 42);
        fs::write(storage.settings_path(), b"{").unwrap();
        assert!(
            storage
                .update_settings(|s| s.tray_hint_shown = false)
                .is_err()
        );
        assert_eq!(fs::read(storage.settings_path()).unwrap(), b"{");
    }

    #[test]
    fn imported_credentials_win_over_in_flight_registration() {
        let dir = tempfile::tempdir().unwrap();
        let store = AppStorage::from_dir(dir.path().into());
        let listener = store.clone();
        let (revision, current) = listener.load_fcm_credentials().unwrap();
        assert!(current.is_none());
        let mut creds: FcmCredentials = serde_json::from_value(serde_json::json!({
            "gcm": {"token":"", "app_id":"", "android_id":"", "security_token":""},
            "keys": {"public":"", "private":"", "secret":""},
            "fcm": {"registration":{"token":"imported"}}
        }))
        .unwrap();
        store.save_fcm_credentials(&creds).unwrap();
        creds.fcm.registration.token = "stale".into();
        assert!(
            !listener
                .finish_registration(revision, Some(&creds))
                .unwrap()
        );
        assert_eq!(
            store.load_fcm_credentials().unwrap().1.unwrap().fcm_token(),
            "imported"
        );
    }

    #[test]
    fn history_merges_do_not_overwrite_imports_or_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = AppStorage::from_dir(dir.path().into());
        let listener = store.clone();
        store.merge_persistent_ids(&["imported".into()]).unwrap();
        assert_eq!(
            listener.merge_persistent_ids(&["next".into()]).unwrap(),
            ["imported", "next"]
        );
        fs::write(store.persistent_ids_path(), b"bad").unwrap();
        assert!(listener.merge_persistent_ids(&["new".into()]).is_err());
        assert_eq!(fs::read(store.persistent_ids_path()).unwrap(), b"bad");
    }

    #[test]
    fn persistent_ids_trimmed_to_256() {
        let dir = TempDir::new().unwrap();
        let storage = AppStorage::from_dir(dir.path().to_path_buf());
        let ids: Vec<String> = (0..300).map(|i| format!("pid-{i}")).collect();
        storage.save_persistent_ids(&ids).unwrap();
        let loaded = storage.load_persistent_ids().unwrap();
        assert_eq!(loaded.len(), MAX_PERSISTENT_IDS);
        assert_eq!(loaded.first().unwrap(), "pid-44");
        assert_eq!(loaded.last().unwrap(), "pid-299");
    }
}
