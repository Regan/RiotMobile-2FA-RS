use crate::core::legacy_import::LegacySourceInspection;
use crate::core::storage::AppStorage;

#[derive(Default)]
pub(crate) struct Migration {
    pub migrated: bool,
    pub warnings: Vec<&'static str>,
}

/// Account changes have already committed. Report ancillary failures separately.
pub(crate) fn migrate(
    storage: &AppStorage,
    source: &LegacySourceInspection,
    migrate_fcm: bool,
    reload: impl FnOnce() -> bool,
) -> Migration {
    let mut report = Migration::default();
    if !source.persistent_ids.is_empty()
        && storage
            .merge_persistent_ids(&source.persistent_ids)
            .is_err()
    {
        tracing::warn!("Could not merge imported push history");
        report.warnings.push("Push history could not be saved.");
    }
    if migrate_fcm && let Some(creds) = &source.fcm_credentials {
        match storage.save_fcm_credentials(creds) {
            Ok(()) => {
                report.migrated = true;
                if !reload() {
                    report
                        .warnings
                        .push("Restart the app to load the imported push credentials.");
                }
            }
            Err(_) => {
                tracing::warn!("Could not save imported push credentials");
                report.warnings.push(
                    "Push credentials could not be imported. The existing device will be used.",
                );
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_history_is_reported_and_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let storage = AppStorage::from_dir(dir.path().into());
        std::fs::write(storage.persistent_ids_path(), b"invalid").unwrap();
        let source = LegacySourceInspection {
            source_path: dir.path().into(),
            accounts: vec![],
            fcm_credentials: None,
            persistent_ids: vec!["new".into()],
            legacy_app_running: false,
        };
        let report = migrate(&storage, &source, false, || panic!("unexpected reload"));
        assert!(!report.migrated);
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(
            std::fs::read(storage.persistent_ids_path()).unwrap(),
            b"invalid"
        );
    }
}
