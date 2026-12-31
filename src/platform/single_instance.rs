//! Per-user Windows single-instance lock (`CreateMutexW`) + Named Pipe activation IPC.

use std::fs::OpenOptions;
use std::io::Write;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use tokio::net::windows::named_pipe::ServerOptions;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
use windows::core::HSTRING;

const SHOW_MSG: &[u8] = b"show\n";

pub fn default_instance_key() -> String {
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
    format!("RiotMobile-2FA-RS-{sanitized}")
}

fn pipe_name(key: &str) -> String {
    format!(r"\\.\pipe\{key}")
}

/// Holds the Windows named mutex for the lifetime of the primary application instance.
pub struct SingleInstanceGuard {
    key: String,
    mutex_handle: HANDLE,
}

unsafe impl Send for SingleInstanceGuard {}
unsafe impl Sync for SingleInstanceGuard {}

impl SingleInstanceGuard {
    /// Tries to become the primary instance for `key`.
    /// Returns `Some(guard)` if this process is the first copy, or `None` if already running.
    pub fn try_acquire(key: String) -> Option<Self> {
        let mutex_name = HSTRING::from(format!("Local\\{key}"));
        let handle = unsafe { CreateMutexW(None, false, &mutex_name) }.ok()?;
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(Self {
            key,
            mutex_handle: handle,
        })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// Starts the async Windows Named Pipe listener on `runtime`, invoking `on_activate`
    /// whenever a secondary launch asks to show/focus this window.
    pub fn spawn_listener(
        &self,
        runtime: &tokio::runtime::Handle,
        on_activate: async_channel::Sender<()>,
    ) {
        let pipe = pipe_name(&self.key);
        runtime.spawn(async move {
            loop {
                let server = match ServerOptions::new()
                    .first_pipe_instance(false)
                    .create(&pipe)
                {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!("Single-instance named pipe create failed: {e}");
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                };
                if server.connect().await.is_ok() {
                    let tx = on_activate.clone();
                    tokio::spawn(async move {
                        let mut s = server;
                        let mut buf = [0u8; 64];
                        if let Ok(n) = s.read(&mut buf).await {
                            if buf[..n].windows(4).any(|w| w == b"show") {
                                let _ = tx.send(()).await;
                            }
                        }
                    });
                }
            }
        });
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.mutex_handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.mutex_handle);
            }
            self.mutex_handle = HANDLE::default();
        }
    }
}

/// Asks the already-running instance to restore & foreground itself.
pub fn activate_existing(key: &str, timeout: Duration) -> bool {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let pipe = pipe_name(key);
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(mut file) = OpenOptions::new().write(true).open(&pipe) {
            if file.write_all(SHOW_MSG).is_ok() {
                let _ = file.flush();
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mutex_exclusion_and_pipe_wakeup() {
        let key = format!("RiotMobile-2FA-RS-test-{}", uuid::Uuid::new_v4().simple());
        let guard = SingleInstanceGuard::try_acquire(key.clone()).expect("first acquire");
        assert!(SingleInstanceGuard::try_acquire(key.clone()).is_none());

        let (tx, rx) = async_channel::bounded(2);
        guard.spawn_listener(&tokio::runtime::Handle::current(), tx);

        // Give pipe server a brief moment to bind
        tokio::time::sleep(Duration::from_millis(50)).await;

        let key_clone = key.clone();
        let reached = tokio::task::spawn_blocking(move || {
            activate_existing(&key_clone, Duration::from_secs(3))
        })
        .await
        .unwrap();
        assert!(reached);

        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("should receive wakeup")
            .unwrap();

        drop(guard);
        let reacquired = SingleInstanceGuard::try_acquire(key);
        assert!(reacquired.is_some());
    }
}
