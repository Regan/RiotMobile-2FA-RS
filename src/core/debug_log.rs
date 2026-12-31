use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;

const MAX_LOG_BYTES: u64 = 2_000_000;
const BACKUP_COUNT: usize = 3;

static DEBUG_ACTIVE: AtomicBool = AtomicBool::new(false);
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub fn is_enabled() -> bool {
    DEBUG_ACTIVE.load(Ordering::Relaxed)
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

    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let _ = LOG_PATH.set(log_path.clone());
    DEBUG_ACTIVE.store(true, Ordering::Relaxed);

    let writer = RotatingFileWriter::new(log_path);
    let filter = EnvFilter::new("riot_mobile_2fa_rs=debug,RiotMobile_2FA_RS=debug,warn");

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_target(true)
        .with_writer(writer)
        .try_init();

    tracing::info!(
        "=== RiotMobile-2FA-RS v{} debug logging active ===",
        crate::version::VERSION
    );
    true
}

/// Masks a token or cookie for safe logging (`first6...last4(len=N)`).
pub fn mask(value: &str) -> String {
    let len = value.len();
    if len == 0 {
        return "<empty>".to_string();
    }
    if len <= 12 {
        return format!("***(len={len})");
    }
    let prefix: String = value.chars().take(6).collect();
    let suffix: String = value.chars().rev().take(4).collect::<String>().chars().rev().collect();
    format!("{prefix}...{suffix}(len={len})")
}

#[derive(Clone)]
struct RotatingFileWriter {
    inner: std::sync::Arc<Mutex<RotatingInner>>,
}

struct RotatingInner {
    path: PathBuf,
    file: Option<File>,
    written: u64,
}

impl RotatingFileWriter {
    fn new(path: PathBuf) -> Self {
        let existing_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new().create(true).append(true).open(&path).ok();
        Self {
            inner: std::sync::Arc::new(Mutex::new(RotatingInner {
                path,
                file,
                written: existing_len,
            })),
        }
    }
}

struct RotatingGuard<'a> {
    writer: &'a RotatingFileWriter,
}

impl<'a> MakeWriter<'a> for RotatingFileWriter {
    type Writer = RotatingGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingGuard { writer: self }
    }
}

impl Write for RotatingGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let Ok(mut guard) = self.writer.inner.lock() else {
            return Ok(buf.len());
        };
        if guard.written + buf.len() as u64 > MAX_LOG_BYTES {
            guard.rotate();
        }
        if let Some(ref mut f) = guard.file {
            let n = f.write(buf)?;
            guard.written += n as u64;
            return Ok(n);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Ok(mut guard) = self.writer.inner.lock() {
            if let Some(ref mut f) = guard.file {
                let _ = f.flush();
            }
        }
        Ok(())
    }
}

impl RotatingInner {
    fn rotate(&mut self) {
        self.file = None;
        for i in (1..=BACKUP_COUNT).rev() {
            let src = if i == 1 {
                self.path.clone()
            } else {
                PathBuf::from(format!("{}.{}", self.path.display(), i - 1))
            };
            let dst = PathBuf::from(format!("{}.{}", self.path.display(), i));
            if src.exists() {
                let _ = fs::remove_file(&dst);
                let _ = fs::rename(&src, &dst);
            }
        }
        self.file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)
            .ok();
        self.written = 0;
    }
}
