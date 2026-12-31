use crate::net::updater::{self, Cancelled, UpdateInfo, check_cancelled};
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Debug, thiserror::Error)]
pub(crate) enum UpdateError {
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
    #[error("Could not download or verify the update.")]
    Download(#[source] anyhow::Error),
    #[error("Could not start the update.")]
    Launch(#[source] anyhow::Error),
}

/// Own the file until the launcher accepts it. Closing the UI, cancelling,
/// or failing to launch all release the staged download.
pub(crate) struct StagedUpdate {
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    launched: bool,
}

impl Drop for StagedUpdate {
    fn drop(&mut self) {
        if !self.launched {
            updater::discard_download(&self.path);
        }
    }
}

impl StagedUpdate {
    pub(crate) fn launch(
        mut self,
        launcher: impl FnOnce(&Path) -> anyhow::Result<()>,
    ) -> Result<(), UpdateError> {
        check_cancelled(&self.cancel)?;
        launcher(&self.path).map_err(UpdateError::Launch)?;
        self.launched = true;
        Ok(())
    }
}

pub(crate) async fn download(
    info: UpdateInfo,
    cancel: Arc<AtomicBool>,
    progress: async_channel::Sender<(u64, u64)>,
) -> Result<StagedUpdate, UpdateError> {
    let exe = std::env::current_exe().map_err(|e| UpdateError::Download(e.into()))?;
    let mut last_pct = None;
    let result = updater::download_update(&info, &exe, cancel.clone(), |done, total| {
        let pct = (u128::from(done) * 100).checked_div(u128::from(total));
        if pct.is_none() || pct != last_pct {
            last_pct = pct;
            let _ = progress.force_send((done, total));
        }
    })
    .await;
    match result {
        Ok(path) => Ok(StagedUpdate {
            path,
            cancel,
            launched: false,
        }),
        Err(err) => {
            check_cancelled(&cancel)?;
            Err(UpdateError::Download(err))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_cancellation_skips_launch_and_removes_download() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.new");
        std::fs::write(&path, b"test").unwrap();
        let staged = StagedUpdate {
            path: path.clone(),
            cancel: Arc::new(AtomicBool::new(true)),
            launched: false,
        };
        assert!(matches!(
            staged.launch(|_| panic!("must not launch")),
            Err(UpdateError::Cancelled(_))
        ));
        assert!(!path.exists());
    }

    #[test]
    fn failed_launch_releases_staged_file_but_success_transfers_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.new");
        let stage = || {
            std::fs::write(&path, b"test").unwrap();
            StagedUpdate {
                path: path.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
                launched: false,
            }
        };
        assert!(matches!(
            stage().launch(|_| anyhow::bail!("failed")),
            Err(UpdateError::Launch(_))
        ));
        assert!(!path.exists());
        stage().launch(|_| Ok(())).unwrap();
        assert!(path.exists());
    }
}
