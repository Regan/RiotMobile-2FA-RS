use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};
use windows::core::HSTRING;

use crate::core::auth_totp::decode_seed;
use crate::core::models::{Account, FcmCredentials};

/// Default data directory used by `Askin242/RiotGames-Mobile-2FA-Bypass`.
pub fn default_legacy_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Riot2FA"))
}

/// Checks whether the original Python Riot2FA app is currently running by probing its
/// per-user Windows named mutex (`Local\Riot2FA-<sanitized_user>`). Read-only.
pub fn is_legacy_python_app_running() -> bool {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    let sanitized: String = user
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mutex_name = HSTRING::from(format!("Local\\Riot2FA-{sanitized}"));
    unsafe {
        match OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            &mutex_name,
        ) {
            Ok(handle) if !handle.is_invalid() => {
                let _ = CloseHandle(handle);
                true
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LegacySourceInspection {
    pub source_path: PathBuf,
    pub accounts: Vec<Account>,
    pub fcm_credentials: Option<FcmCredentials>,
    pub persistent_ids: Vec<String>,
    pub legacy_app_running: bool,
}

/// Reads accounts (and optional FCM credentials / persistent IDs) from either a
/// Riot2FA directory (e.g. `%APPDATA%\Riot2FA`) or a direct `accounts.json` file.
/// Never writes to or modifies the source.
pub fn inspect_legacy_source(path: &Path) -> Result<LegacySourceInspection> {
    let (accounts_file, dir_opt) = if path.is_dir() {
        (path.join("accounts.json"), Some(path.to_path_buf()))
    } else {
        (path.to_path_buf(), path.parent().map(Path::to_path_buf))
    };

    let raw_accounts = fs::read_to_string(&accounts_file)
        .with_context(|| format!("could not read {}", accounts_file.display()))?;
    let accounts: Vec<Account> = serde_json::from_str(&raw_accounts)
        .with_context(|| format!("invalid JSON in {}", accounts_file.display()))?;

    let mut fcm_credentials = None;
    let mut persistent_ids = Vec::new();

    if let Some(dir) = dir_opt {
        let creds_file = dir.join("fcm_credentials.json");
        if creds_file.is_file()
            && let Ok(raw) = fs::read_to_string(&creds_file)
            && let Ok(parsed) = serde_json::from_str::<FcmCredentials>(&raw)
        {
            fcm_credentials = Some(parsed);
        }
        let pids_file = dir.join("fcm_persistent_ids.json");
        if pids_file.is_file()
            && let Ok(raw) = fs::read_to_string(&pids_file)
            && let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw)
        {
            persistent_ids = parsed;
        }
    }

    Ok(LegacySourceInspection {
        source_path: accounts_file,
        accounts,
        fcm_credentials,
        persistent_ids,
        legacy_app_running: is_legacy_python_app_running(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportMatchKind {
    /// Neither normalized seed nor PUUID matches any existing entry.
    New,
    /// Same normalized seed and incoming entry brings no new or fresher data.
    ExactDuplicate {
        existing_index: usize,
    },
    /// Same normalized seed and incoming entry adds missing metadata or fresher SSO.
    UpgradeMerge {
        existing_index: usize,
        reasons: Vec<String>,
    },
    /// Same PUUID but different TOTP seed (e.g., 2FA disabled & re-enabled).
    PuuidConflict {
        existing_index: usize,
    },
    BatchConflict,
    Blocked(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportAction {
    Add,
    Merge,
    Skip,
    Replace,
    KeepBoth,
}

impl ImportAction {
    pub fn label(self) -> &'static str {
        match self {
            ImportAction::Add => "Add",
            ImportAction::Merge => "Merge",
            ImportAction::Skip => "Skip",
            ImportAction::Replace => "Replace",
            ImportAction::KeepBoth => "Keep both",
        }
    }

    pub fn available_for(kind: &ImportMatchKind) -> &'static [ImportAction] {
        match kind {
            ImportMatchKind::Blocked(_) => &[ImportAction::Skip],
            ImportMatchKind::BatchConflict => &[ImportAction::Skip, ImportAction::KeepBoth],
            ImportMatchKind::New => &[ImportAction::Add, ImportAction::Skip],
            ImportMatchKind::ExactDuplicate { .. } => &[ImportAction::Skip],
            ImportMatchKind::UpgradeMerge { .. } => &[
                ImportAction::Merge,
                ImportAction::Skip,
                ImportAction::Replace,
            ],
            ImportMatchKind::PuuidConflict { .. } => &[
                ImportAction::Replace,
                ImportAction::Skip,
                ImportAction::KeepBoth,
            ],
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportPlanRow {
    pub incoming: Account,
    pub kind: ImportMatchKind,
    pub action: ImportAction,
}

impl ImportPlanRow {
    pub fn summary_detail(&self) -> String {
        match &self.kind {
            ImportMatchKind::Blocked(reason) => reason.to_string(),
            ImportMatchKind::BatchConflict => {
                "Riot account repeated in file with another seed".into()
            }
            ImportMatchKind::New => {
                if self.incoming.has_push_capability() {
                    "New · Push + QR session".to_string()
                } else {
                    "New · TOTP only".to_string()
                }
            }
            ImportMatchKind::ExactDuplicate { .. } => "Seed already saved".to_string(),
            ImportMatchKind::UpgradeMerge { reasons, .. } => reasons.join(" · "),
            ImportMatchKind::PuuidConflict { .. } => {
                "Same Riot account (PUUID), different 2FA seed!".to_string()
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportApplySummary {
    pub added: usize,
    pub merged: usize,
    pub replaced: usize,
    pub skipped: usize,
    /// Indices in the resulting `accounts` vec that should have push re-registered.
    pub push_refresh_indices: Vec<usize>,
}

impl ImportApplySummary {
    pub fn toast_message(&self) -> String {
        let mut parts = Vec::new();
        if self.added > 0 {
            parts.push(format!("added {}", self.added));
        }
        if self.merged > 0 {
            parts.push(format!("merged {}", self.merged));
        }
        if self.replaced > 0 {
            parts.push(format!("replaced {}", self.replaced));
        }
        if self.skipped > 0 {
            parts.push(format!("skipped {}", self.skipped));
        }
        if parts.is_empty() {
            "No changes applied".to_string()
        } else {
            let joined = parts.join(", ");
            let mut chars = joined.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => joined,
            }
        }
    }
}

/// Classifies every incoming account against `existing` and chooses safe defaults.
pub fn plan_import(existing: &[Account], incoming: &[Account]) -> Vec<ImportPlanRow> {
    let mut rows = Vec::with_capacity(incoming.len());
    let mut seen_incoming_seeds: HashSet<String> = HashSet::new();

    let mut seen_ids = HashSet::new();
    for inc in incoming {
        if decode_seed(&inc.seed).is_err() {
            rows.push(ImportPlanRow {
                incoming: inc.clone(),
                kind: ImportMatchKind::Blocked("Invalid Base32 seed"),
                action: ImportAction::Skip,
            });
            continue;
        }
        let norm_seed = inc.normalized_seed();
        let seed_match = existing
            .iter()
            .position(|e| e.normalized_seed() == norm_seed);
        let id = inc.riot_id_key();
        let id_match = id.and_then(|id| existing.iter().position(|a| a.riot_id_key() == Some(id)));
        let blocked = if !seen_incoming_seeds.insert(norm_seed) {
            Some("Repeated seed in file")
        } else if let Some(idx) = seed_match
            && let Some(id) = id
            && (existing[idx].riot_id_key().is_some_and(|saved| saved != id)
                || (existing[idx].riot_id_key().is_none() && id_match.is_some()))
        {
            Some("Seed and Riot account IDs disagree")
        } else {
            None
        };
        if let Some(reason) = blocked {
            rows.push(ImportPlanRow {
                incoming: inc.clone(),
                kind: ImportMatchKind::Blocked(reason),
                action: ImportAction::Skip,
            });
            continue;
        }
        if id.is_some_and(|id| !seen_ids.insert(id)) {
            rows.push(ImportPlanRow {
                incoming: inc.clone(),
                kind: if seed_match.is_some() {
                    ImportMatchKind::Blocked("Riot account and seed already present")
                } else {
                    ImportMatchKind::BatchConflict
                },
                action: ImportAction::Skip,
            });
            continue;
        }

        if let Some(idx) = seed_match {
            let reasons = compute_upgrade_reasons(&existing[idx], inc);
            if reasons.is_empty() {
                rows.push(ImportPlanRow {
                    incoming: inc.clone(),
                    kind: ImportMatchKind::ExactDuplicate {
                        existing_index: idx,
                    },
                    action: ImportAction::Skip,
                });
            } else {
                rows.push(ImportPlanRow {
                    incoming: inc.clone(),
                    kind: ImportMatchKind::UpgradeMerge {
                        existing_index: idx,
                        reasons,
                    },
                    action: ImportAction::Merge,
                });
            }
            continue;
        }

        // 2. Check PUUID match with different seed
        if let Some(idx) = id_match {
            rows.push(ImportPlanRow {
                incoming: inc.clone(),
                kind: ImportMatchKind::PuuidConflict {
                    existing_index: idx,
                },
                // Safe default: highlight conflict; user decides, default to Skip unless user chooses Replace
                action: ImportAction::Skip,
            });
            continue;
        }

        // 3. Brand new account
        rows.push(ImportPlanRow {
            incoming: inc.clone(),
            kind: ImportMatchKind::New,
            action: ImportAction::Add,
        });
    }

    rows
}

fn compute_upgrade_reasons(existing: &Account, incoming: &Account) -> Vec<String> {
    let mut reasons = Vec::new();

    if Account::is_generic_name(&existing.name) && !Account::is_generic_name(&incoming.name) {
        reasons.push(format!("Sets name to {}", incoming.name));
    }
    if existing.riot_id_key().is_none() && incoming.riot_id_key().is_some() {
        reasons.push("Adds PUUID".to_string());
    }
    if !existing.has_sso() && incoming.has_sso() {
        reasons.push("Adds Push + QR session".to_string());
    } else if existing.has_sso() && incoming.has_sso() {
        match (existing.sso_expires, incoming.sso_expires) {
            (None, Some(_)) => reasons.push("Upgrades to persistent SSO".to_string()),
            (Some(old_exp), Some(new_exp)) if new_exp > old_exp => {
                reasons.push("Newer SSO session".to_string());
            }
            _ => {}
        }
    }
    if existing.access_token.is_none() && incoming.access_token.is_some() {
        reasons.push("Adds access token".to_string());
    }
    reasons
}

fn merge_account(target: &mut Account, incoming: &Account) {
    if Account::is_generic_name(&target.name) && !Account::is_generic_name(&incoming.name) {
        target.name = incoming.name.clone();
    }
    if target.riot_id_key().is_none() && incoming.riot_id_key().is_some() {
        target.puuid = incoming.puuid.clone();
    }

    let take_incoming_sso = if !target.has_sso() && incoming.has_sso() {
        true
    } else if target.has_sso() && incoming.has_sso() {
        match (target.sso_expires, incoming.sso_expires) {
            (None, Some(_)) => true,
            (Some(old_exp), Some(new_exp)) => new_exp > old_exp,
            _ => false,
        }
    } else {
        false
    };

    if take_incoming_sso {
        target.sso = incoming.sso.clone();
        target.sso_expires = incoming.sso_expires;
        if incoming.access_token.is_some() {
            target.access_token = incoming.access_token.clone();
        }
    } else if target.access_token.is_none() && incoming.access_token.is_some() {
        target.access_token = incoming.access_token.clone();
    }

    for (k, v) in &incoming.extra {
        target.extra.entry(k.clone()).or_insert_with(|| v.clone());
    }
}

/// Applies the confirmed `plan` onto a cloned copy of `existing` accounts (pure/transactional).
pub fn apply_import_plan(
    existing: &[Account],
    plan: &[ImportPlanRow],
) -> (Vec<Account>, ImportApplySummary) {
    let mut out = existing.to_vec();
    let mut summary = ImportApplySummary::default();

    for row in plan {
        if !ImportAction::available_for(&row.kind).contains(&row.action)
            || (row.action != ImportAction::Skip && decode_seed(&row.incoming.seed).is_err())
        {
            summary.skipped += 1;
            continue;
        }
        match row.action {
            ImportAction::Skip => {
                summary.skipped += 1;
            }
            ImportAction::Add | ImportAction::KeepBoth => {
                let idx = out.len();
                let should_push = row.incoming.has_push_capability();
                out.push(row.incoming.clone());
                summary.added += 1;
                if should_push {
                    summary.push_refresh_indices.push(idx);
                }
            }
            ImportAction::Merge => {
                if let ImportMatchKind::UpgradeMerge { existing_index, .. } = row.kind
                    && let Some(slot) = out.get_mut(existing_index)
                {
                    merge_account(slot, &row.incoming);
                    summary.merged += 1;
                    if slot.has_push_capability() {
                        summary.push_refresh_indices.push(existing_index);
                    }
                }
            }
            ImportAction::Replace => {
                let target_idx = match row.kind {
                    ImportMatchKind::UpgradeMerge { existing_index, .. }
                    | ImportMatchKind::PuuidConflict { existing_index }
                    | ImportMatchKind::ExactDuplicate { existing_index } => Some(existing_index),
                    _ => None,
                };
                if let Some(idx) = target_idx
                    && let Some(slot) = out.get_mut(idx)
                {
                    *slot = row.incoming.clone();
                    summary.replaced += 1;
                    if slot.has_push_capability() {
                        summary.push_refresh_indices.push(idx);
                    }
                }
            }
        }
    }

    (out, summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::storage::union_persistent_ids;
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn full_acct(name: &str, seed: &str, puuid: &str, exp: i64) -> Account {
        Account {
            name: name.into(),
            seed: seed.into(),
            puuid: Some(puuid.into()),
            sso: Some(HashMap::from([("ssid".into(), format!("ssid-{exp}"))])),
            sso_expires: Some(exp),
            access_token: Some("tok".into()),
            extra: HashMap::new(),
        }
    }

    #[test]
    fn repeated_seeds_and_ids_in_one_file_are_reviewable_and_skipped_by_default() {
        let incoming = [
            full_acct("first", "AA", "id", 100),
            full_acct("repeat", "a-a=", "id", 110),
            full_acct("other", "BA", "id", 200),
        ];
        let mut plan = plan_import(&[], &incoming);
        assert!(matches!(plan[1].kind, ImportMatchKind::Blocked(_)));
        assert_eq!(plan[2].kind, ImportMatchKind::BatchConflict);
        let (result, summary) = apply_import_plan(&[], &plan);
        assert_eq!(result, incoming[..1]);
        assert_eq!(summary.skipped, 2);
        plan[2].action = ImportAction::KeepBoth;
        assert_eq!(apply_import_plan(&[], &plan).0.len(), 2);
    }

    #[test]
    fn conflicting_identity_cannot_merge_session_or_claim_another_card() {
        let existing = [
            full_acct("one", "AA", "id", 100),
            Account::new("manual", "BA"),
        ];
        for inc in [
            full_acct("bad", "AA", "other", 300),
            full_acct("bad", "BA", "id", 300),
        ] {
            let plan = plan_import(&existing, &[inc]);
            assert!(matches!(plan[0].kind, ImportMatchKind::Blocked(_)));
            assert_eq!(apply_import_plan(&existing, &plan).0, existing);
        }
    }

    #[test]
    fn invalid_seeds_cannot_be_added_or_replace_an_account() {
        let existing = [full_acct("saved", "MZXW6YTB", "id", 100)];
        let invalid = full_acct("bad", "INVALID!", "id", 200);
        let shared = crate::core::share::export_account(&invalid).unwrap();
        let shared = crate::core::share::import_account(&shared).unwrap();
        let batch = [
            shared,
            Account::new("blank", "-="),
            Account::new("new", "!"),
        ];
        let plan = plan_import(&existing, &batch);
        for row in &plan {
            assert!(matches!(row.kind, ImportMatchKind::Blocked(_)));
            assert_eq!(
                ImportAction::available_for(&row.kind),
                &[ImportAction::Skip]
            );
            assert_eq!(row.summary_detail(), "Invalid Base32 seed");
        }
        // Also validate at commit, even if a previously valid plan is modified.
        let mut plan = plan_import(&existing, &[full_acct("other", "BA", "id", 200)]);
        plan[0].action = ImportAction::Replace;
        plan[0].incoming = invalid;
        let (after, summary) = apply_import_plan(&existing, &plan);
        assert_eq!(after, existing);
        assert_eq!(summary.skipped, 1);
    }

    #[test]
    fn duplicate_merge_and_conflict_planning_and_apply() {
        let existing = vec![
            full_acct("VexMain#NA1", "JBSWY3DPEHPK3PXP", "puuid-1", 1000),
            Account::new("MyCustomAlt", "MZXW6YTBOI======"), // TOTP-only, padded
            full_acct("SmurfDiff#EUW", "KRUGS4ZANFZSAYJA", "puuid-3", 1000),
        ];

        let incoming = vec![
            // Exact duplicate (different casing/whitespace)
            full_acct("VexMain#NA1", "jbswy3dp ehpk3pxp", "puuid-1", 1000),
            // Upgradeable duplicate (unpadded matching seed, adds puuid + sso)
            full_acct("OldAlt#KR1", "MZXW6YTBOI", "puuid-2", 2000),
            // Same PUUID, different seed -> Conflict
            full_acct("SmurfDiff#EUW", "NBSWY3DPEHPK3PXP", "puuid-3", 2500),
            // Brand new
            full_acct("ValoRanked#NA1", "ONXW2ZJAMRQXIYI=", "puuid-4", 3000),
        ];

        let mut plan = plan_import(&existing, &incoming);
        assert_eq!(plan.len(), 4);
        assert!(matches!(
            plan[0].kind,
            ImportMatchKind::ExactDuplicate { existing_index: 0 }
        ));
        assert_eq!(plan[0].action, ImportAction::Skip);

        assert!(matches!(
            plan[1].kind,
            ImportMatchKind::UpgradeMerge {
                existing_index: 1,
                ..
            }
        ));
        assert_eq!(plan[1].action, ImportAction::Merge);

        assert!(matches!(
            plan[2].kind,
            ImportMatchKind::PuuidConflict { existing_index: 2 }
        ));
        // Safe default does not blindly overwrite seed
        assert_eq!(plan[2].action, ImportAction::Skip);
        // Simulate user choosing Replace on the conflict
        plan[2].action = ImportAction::Replace;

        assert_eq!(plan[3].kind, ImportMatchKind::New);
        assert_eq!(plan[3].action, ImportAction::Add);

        let (result, summary) = apply_import_plan(&existing, &plan);
        assert_eq!(result.len(), 4);
        assert_eq!(summary.added, 1);
        assert_eq!(summary.merged, 1);
        assert_eq!(summary.replaced, 1);
        assert_eq!(summary.skipped, 1);

        // Merged entry keeps custom display name "MyCustomAlt" and gains PUUID + SSO!
        assert_eq!(result[1].name, "MyCustomAlt");
        assert_eq!(result[1].puuid.as_deref(), Some("puuid-2"));
        assert!(result[1].has_push_capability());

        // Replaced conflict has new seed
        assert_eq!(result[2].seed, "NBSWY3DPEHPK3PXP");

        // Brand new added at end
        assert_eq!(result[3].name, "ValoRanked#NA1");
    }

    #[test]
    fn inspect_legacy_folder_reads_without_modifying() {
        let dir = TempDir::new().unwrap();
        let accts_json = r#"[{"name":"A#1","seed":"JBSWY3DP","extra_field":42}]"#;
        fs::write(dir.path().join("accounts.json"), accts_json).unwrap();
        fs::write(dir.path().join("fcm_persistent_ids.json"), r#"["p1","p2"]"#).unwrap();

        let inspected = inspect_legacy_source(dir.path()).unwrap();
        assert_eq!(inspected.accounts.len(), 1);
        assert_eq!(inspected.accounts[0].name, "A#1");
        assert_eq!(inspected.accounts[0].extra.get("extra_field").unwrap(), 42);
        assert_eq!(inspected.persistent_ids, vec!["p1", "p2"]);
        assert!(inspected.fcm_credentials.is_none());

        // Source untouched
        assert_eq!(
            fs::read_to_string(dir.path().join("accounts.json")).unwrap(),
            accts_json
        );
    }

    #[test]
    fn persistent_ids_union_deduplicates_and_caps() {
        let a = vec!["1".into(), "2".into(), "3".into()];
        let b = vec!["2".into(), "4".into()];
        assert_eq!(union_persistent_ids(&a, &b), vec!["1", "2", "3", "4"]);
    }
}
