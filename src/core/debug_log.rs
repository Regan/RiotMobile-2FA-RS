use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

const MAX_LOG_BYTES: u64 = 2_000_000;
const BACKUP_COUNT: usize = 3;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn is_enabled() -> bool {
    LOG_PATH.get().is_some()
}

pub fn log_file_path() -> Option<&'static Path> {
    LOG_PATH.get().map(PathBuf::as_path)
}

/// Initializes opt-in rotating file debug logging when `RIOT2FA_DEBUG` is set or `force == true`.
pub fn init(log_path: PathBuf, force: bool) -> bool {
    let env_on = std::env::var("RIOT2FA_DEBUG")
        .map(|v| !v.is_empty() && v != "0")
        .unwrap_or(false);
    if !force && !env_on {
        return false;
    }

    let Ok(writer) = RotatingFileWriter::new(log_path.clone()) else {
        return false;
    };
    let filter = EnvFilter::new("riot_mobile_2fa_rs=debug,RiotMobile_2FA_RS=debug,warn");

    if tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_target(true)
        .with_writer(writer)
        .try_init()
        .is_err()
    {
        return is_enabled();
    }
    let _ = LOG_PATH.set(log_path);

    tracing::info!(
        "=== RiotMobile-2FA-RS v{} debug logging active ===",
        crate::version::VERSION
    );
    true
}

/// Keep credentials, their lengths and identifying fragments out of log output.
pub fn mask(_: &str) -> &'static str {
    "[REDACTED]"
}

struct RotatingFileWriter {
    inner: Mutex<RotatingInner>,
}

struct RotatingInner {
    path: PathBuf,
    file: File,
    written: u64,
}

impl RotatingFileWriter {
    fn new(path: PathBuf) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let pending = path.with_added_extension("rotating");
        if pending.is_file() && !path.try_exists()? {
            // A prior process stopped between renaming the log and opening its successor.
            fs::rename(pending, &path)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            inner: Mutex::new(RotatingInner {
                path,
                file,
                written,
            }),
        })
    }
}

struct RotatingGuard<'a>(std::sync::MutexGuard<'a, RotatingInner>);

impl<'a> MakeWriter<'a> for RotatingFileWriter {
    type Writer = RotatingGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingGuard(
            self.inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }
}

impl Write for RotatingGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let inner = &mut self.0;
        if inner.written.saturating_add(buf.len() as u64) > MAX_LOG_BYTES {
            // Keep appending through the open handle if rotation is temporarily blocked.
            let _ = inner.rotate();
        }
        let n = inner.file.write(buf)?;
        inner.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.file.flush()
    }
}

impl RotatingInner {
    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        // Move the active file first. A Windows reader denying delete access must
        // neither truncate the current log nor displace the existing backups.
        let pending = self.path.with_added_extension("rotating");
        if pending.try_exists()? {
            self.archive(&pending)?;
        }
        fs::rename(&self.path, &pending)?;
        match OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&self.path)
        {
            Ok(file) => {
                self.file = file;
                self.written = 0;
                self.archive(&pending)
            }
            Err(err) => {
                if !self.path.try_exists()? {
                    fs::rename(pending, &self.path)?;
                }
                Err(err)
            }
        }
    }

    fn archive(&self, pending: &Path) -> io::Result<()> {
        for i in (2..=BACKUP_COUNT).rev() {
            let src = self.path.with_added_extension((i - 1).to_string());
            let dst = self.path.with_added_extension(i.to_string());
            match fs::rename(src, dst) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                other => other?,
            }
        }
        fs::rename(pending, self.path.with_added_extension("1"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking_does_not_disclose_values_or_lengths() {
        for secret in ["", "x", "prefix-secret-suffix", "🔒🔒🔒🔒"] {
            assert_eq!(mask(secret), "[REDACTED]");
        }
    }

    #[test]
    fn invalid_destination_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        assert!(RotatingFileWriter::new(dir.path().to_owned()).is_err());
    }

    #[test]
    fn interrupted_rotation_recovers_the_original_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("debug.log");
        fs::write(path.with_added_extension("rotating"), b"history").unwrap();
        let writer = RotatingFileWriter::new(path.clone()).unwrap();
        writer.make_writer().write_all(b" more").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"history more");
    }

    #[test]
    fn rotation_keeps_the_three_most_recent_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("debug.log");
        let writer = RotatingFileWriter::new(path.clone()).unwrap();
        for n in 0..=4 {
            let mut log = writer.make_writer();
            if n != 0 {
                log.0.written = MAX_LOG_BYTES;
            }
            log.write_all(&[n]).unwrap();
        }
        assert_eq!(fs::read(&path).unwrap(), [4]);
        for i in 1..=3 {
            assert_eq!(
                fs::read(path.with_added_extension(i.to_string())).unwrap(),
                [4 - i]
            );
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
    }

    #[cfg(windows)]
    #[test]
    fn locked_log_appends_without_erasing_history_then_recovers() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("debug.log");
        fs::write(&path, b"old").unwrap();
        let prior = path.with_added_extension("1");
        fs::write(&prior, b"prior").unwrap();
        let writer = RotatingFileWriter::new(path.clone()).unwrap();
        let lock = File::options()
            .read(true)
            .share_mode(3)
            .open(&path)
            .unwrap();
        let mut log = writer.make_writer();
        log.0.written = MAX_LOG_BYTES;
        log.write_all(b" more").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"old more");
        assert_eq!(fs::read(&prior).unwrap(), b"prior");
        drop(lock);
        log.write_all(b"new").unwrap();
        assert_eq!(fs::read(&prior).unwrap(), b"old more");
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}
