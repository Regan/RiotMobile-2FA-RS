use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use futures_util::StreamExt;
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

use crate::version::{GITHUB_REPO, VERSION};

const WAIT_PID_FLAG: &str = "--wait-pid";
const UPDATE_TEMP_DIR_PREFIX: &str = "riotmobile2fa-update-";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: String,
    pub url: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub sha256_url: Option<String>,
    pub notes: String,
}

fn parse_version(raw: &str) -> Option<Version> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    if let Ok(version) = Version::parse(cleaned) {
        return Some(version);
    }
    // Older releases used short versions such as v1 or v1.2.
    let mut parts = cleaned.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    parts
        .next()
        .is_none()
        .then(|| Version::new(major, minor, 0))
}

/// Returns `true` if `exe_path` sits alongside an Inno Setup uninstaller (`unins000.exe`),
/// indicating a per-user installed copy rather than a standalone portable executable.
pub fn is_installed_copy(exe_path: &Path) -> bool {
    exe_path
        .parent()
        .is_some_and(|dir| dir.join("unins000.exe").is_file())
}

fn select_release_asset(assets: &[Value], is_installed: bool) -> Option<(String, String)> {
    let find_asset = |predicate: &dyn Fn(&str) -> bool| -> Option<(String, String)> {
        assets.iter().find_map(|a| {
            let name = a.get("name").and_then(Value::as_str)?;
            if predicate(&name.to_ascii_lowercase()) {
                let url = a.get("browser_download_url").and_then(Value::as_str)?;
                Some((name.to_string(), url.to_string()))
            } else {
                None
            }
        })
    };

    if is_installed {
        find_asset(&|n| n.ends_with("-setup.exe")).or_else(|| find_asset(&|n| n.ends_with(".exe")))
    } else {
        find_asset(&|n| n.ends_with("-portable.exe"))
            .or_else(|| find_asset(&|n| n.ends_with(".exe") && !n.ends_with("-setup.exe")))
            .or_else(|| find_asset(&|n| n.ends_with("-setup.exe")))
    }
}

pub async fn check_for_update() -> Result<Option<UpdateInfo>> {
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let installed = std::env::current_exe()
        .map(|exe| is_installed_copy(&exe))
        .unwrap_or(false);
    check_for_update_at_mode(&api_url, VERSION, installed).await
}

pub async fn check_for_update_at(
    api_url: &str,
    current_version: &str,
) -> Result<Option<UpdateInfo>> {
    check_for_update_at_mode(api_url, current_version, false).await
}

async fn check_for_update_at_mode(
    api_url: &str,
    current_version: &str,
    is_installed: bool,
) -> Result<Option<UpdateInfo>> {
    crate::net::ensure_tls_provider();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("RiotMobile-2FA-RS-Updater")
        .build()?;
    let release: Value = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .context("missing release tag")?
        .to_string();
    let latest_ver = parse_version(&tag).context("invalid release version")?;
    let curr_ver = parse_version(current_version).context("invalid current version")?;
    if latest_ver <= curr_ver {
        return Ok(None);
    }

    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let chosen = select_release_asset(&assets, is_installed);

    let sha256_url = chosen.as_ref().and_then(|(name, _)| {
        let target_sha = format!("{}.sha256", name.to_ascii_lowercase());
        assets.iter().find_map(|a| {
            let n = a.get("name").and_then(Value::as_str)?;
            if n.eq_ignore_ascii_case(&target_sha) {
                a.get("browser_download_url")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            } else {
                None
            }
        })
    });

    Ok(Some(UpdateInfo {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        tag,
        url: release
            .get("html_url")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("https://github.com/{GITHUB_REPO}/releases/latest")),
        asset_name: chosen.as_ref().map(|(n, _)| n.clone()),
        asset_url: chosen.map(|(_, u)| u),
        sha256_url,
        notes: release
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
    }))
}

#[derive(Debug, thiserror::Error)]
#[error("Update cancelled")]
pub struct Cancelled;

pub fn check_cancelled(flag: &AtomicBool) -> Result<(), Cancelled> {
    if flag.load(Ordering::Relaxed) {
        Err(Cancelled)
    } else {
        Ok(())
    }
}

/// Validates that an update download URL uses HTTPS and points to GitHub's release hosts.
pub fn validate_download_url(raw: &str) -> Result<()> {
    let parsed = Url::parse(raw).context("invalid update download URL")?;
    if parsed.scheme() != "https" {
        return Err(anyhow!("update download URL must use HTTPS"));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("update download URL missing host"))?
        .to_ascii_lowercase();
    let allowed = host == "github.com"
        || host == "githubusercontent.com"
        || host.ends_with(".githubusercontent.com");
    if !allowed {
        return Err(anyhow!("unexpected update download host: {host}"));
    }
    Ok(())
}

/// Downloads an update asset with progress reporting, cancellation, HTTPS host validation,
/// and mandatory SHA-256 verification.
pub async fn download_update(
    info: &UpdateInfo,
    target_exe: &Path,
    cancelled: Arc<AtomicBool>,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf> {
    download_update_inner(info, target_exe, cancelled, true, on_progress).await
}

async fn download_update_inner(
    info: &UpdateInfo,
    target_exe: &Path,
    cancelled: Arc<AtomicBool>,
    validate_hosts: bool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf> {
    check_cancelled(&cancelled)?;
    let asset_url = info
        .asset_url
        .as_deref()
        .ok_or_else(|| anyhow!("release contains no downloadable Windows executable"))?;
    let sha_url = info.sha256_url.as_deref().ok_or_else(|| {
        anyhow!("release is missing a published SHA-256 checksum; download aborted")
    })?;
    if validate_hosts {
        validate_download_url(asset_url)?;
        validate_download_url(sha_url)?;
    }

    let is_installer = info
        .asset_name
        .as_deref()
        .is_some_and(|n| n.to_ascii_lowercase().ends_with("-setup.exe"));

    crate::net::ensure_tls_provider();
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .user_agent("RiotMobile-2FA-RS-Updater");
    if validate_hosts {
        builder = builder.redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() != "https" {
                attempt.error("refusing non-HTTPS update redirect")
            } else {
                attempt.follow()
            }
        }));
    }
    let client = builder.build()?;

    let expected_sha256 = fetch_expected_sha256(&client, sha_url)
        .await
        .context("could not verify the published checksum")?;

    let dest_path = if is_installer {
        let dir = std::env::temp_dir().join(format!(
            "{UPDATE_TEMP_DIR_PREFIX}{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir(&dir)?;
        dir.join("RiotMobile-2FA-RS-setup.exe")
    } else {
        let mut s = target_exe.as_os_str().to_os_string();
        s.push(format!(".{}.new", uuid::Uuid::new_v4().simple()));
        PathBuf::from(s)
    };

    let result = (async {
        check_cancelled(&cancelled)?;
        let resp = client.get(asset_url).send().await?.error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        let mut stream = resp.bytes_stream();
        let mut file = File::create_new(&dest_path)?;
        let mut hasher = Sha256::new();
        let mut done: u64 = 0;

        while let Some(chunk) = stream.next().await {
            check_cancelled(&cancelled)?;
            let bytes = chunk?;
            file.write_all(&bytes)?;
            hasher.update(&bytes);
            done += bytes.len() as u64;
            on_progress(done, total);
        }
        file.flush()?;
        file.sync_all()?;

        if done == 0 || (total > 0 && done != total) {
            return Err(anyhow!("Download incomplete ({done} of {total} bytes)"));
        }

        let actual = data_encoding::HEXLOWER.encode(&hasher.finalize());
        if actual != expected_sha256 {
            return Err(anyhow!(
                "SHA-256 verification failed (expected {expected_sha256}, got {actual})"
            ));
        }
        check_cancelled(&cancelled)?;
        Ok(dest_path.clone())
    })
    .await;

    if result.is_err() {
        discard_download(&dest_path);
    }
    result
}

pub(crate) fn discard_download(path: &Path) {
    let _ = fs::remove_file(path);
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("RiotMobile-2FA-RS-setup.exe"))
        && let Some(parent) = path.parent()
    {
        let _ = fs::remove_dir(parent);
    }
}

async fn fetch_expected_sha256(client: &reqwest::Client, url: &str) -> Result<String> {
    let text = client
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let hex = text
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow!("empty sha256 file"))?
        .to_ascii_lowercase();
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(hex)
    } else {
        Err(anyhow!("malformed sha256 digest"))
    }
}

/// Atomically swaps `current_exe` with `new_path` using Windows' ability to rename a
/// running executable: moves `current_exe -> <current_exe>.<id>.old`, then moves
/// `new_path -> current_exe`, rolling back automatically if the second move fails.
/// Returns the backup `.old` path on success.
fn swap_executable(current_exe: &Path, new_path: &Path) -> Result<PathBuf> {
    let mut backup_os = current_exe.as_os_str().to_os_string();
    backup_os.push(format!(".{}.old", uuid::Uuid::new_v4().simple()));
    let backup_path = PathBuf::from(backup_os);

    fs::rename(current_exe, &backup_path).with_context(|| {
        format!(
            "failed to stage current executable aside to {}",
            backup_path.display()
        )
    })?;

    if let Err(err) = fs::rename(new_path, current_exe) {
        let _ = fs::rename(&backup_path, current_exe);
        return Err(err).with_context(|| {
            format!(
                "failed to move updated executable into {}",
                current_exe.display()
            )
        });
    }

    Ok(backup_path)
}

/// Launches the downloaded installer or performs a native Windows rename-swap & relaunch
/// (no `.bat` script or `cmd.exe`), passing `--wait-pid` so the new instance waits cleanly
/// for the old process to release its single-instance mutex and `.old` file lock.
pub fn launch_swap(new_path: &Path) -> Result<()> {
    let name_lower = new_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if name_lower.ends_with("-setup.exe") {
        Command::new(new_path)
            .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .spawn()
            .with_context(|| format!("failed to start installer {}", new_path.display()))?;
        return Ok(());
    }

    let current_exe = std::env::current_exe().context("cannot determine current executable")?;
    let backup_path = swap_executable(&current_exe, new_path)?;

    let pid_arg = std::process::id().to_string();
    if let Err(err) = Command::new(&current_exe)
        .args([WAIT_PID_FLAG, &pid_arg])
        .spawn()
    {
        // Roll back the swap if the new executable cannot be spawned.
        let _ = fs::rename(&current_exe, new_path);
        let _ = fs::rename(&backup_path, &current_exe);
        return Err(err).context("failed to launch updated executable");
    }

    Ok(())
}

/// If started with `--wait-pid <pid>` after a self-update, waits up to 10 seconds for the
/// previous process to exit before acquiring the single-instance lock or cleaning `.old` files.
pub fn wait_for_parent_exit_from_args() {
    let mut args = std::env::args().skip(1);
    let mut wait_pid = None;
    while let Some(arg) = args.next() {
        if arg == WAIT_PID_FLAG
            && let Some(raw) = args.next()
            && let Ok(pid) = raw.parse::<u32>()
            && pid != 0
            && pid != std::process::id()
        {
            wait_pid = Some(pid);
            break;
        }
    }
    let Some(pid) = wait_pid else {
        return;
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
            && !handle.is_invalid()
        {
            let _ = WaitForSingleObject(handle, 10_000);
            let _ = CloseHandle(handle);
        }
    }
}

/// Removes leftover `<exe>.*.old` backups, legacy `.update.bat` scripts next to the
/// running binary, and stale `riotmobile2fa-update-*` installer temp folders.
pub fn cleanup_old_binaries() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_old_binaries_near(&exe);
    }
    cleanup_stale_update_dirs_in(&std::env::temp_dir());
}

fn cleanup_stale_update_dirs_in(base: &Path) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with(UPDATE_TEMP_DIR_PREFIX) && path.is_dir() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn cleanup_old_binaries_near(exe_path: &Path) {
    let (Some(parent), Some(exe_name)) = (
        exe_path.parent(),
        exe_path.file_name().and_then(|s| s.to_str()),
    ) else {
        return;
    };
    let prefix = format!("{exe_name}.");
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with(&prefix) && (name.ends_with(".old") || name.ends_with(".update.bat")) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn malformed_versions_are_not_treated_as_current() {
        assert_eq!(parse_version("v1.2"), Some(Version::new(1, 2, 0)));
        assert_eq!(parse_version("vgarbage"), None);
        assert_eq!(parse_version(""), None);
        assert!(parse_version("v1.0.0-rc.1").unwrap() < parse_version("v1.0.0").unwrap());
    }

    #[tokio::test]
    async fn malformed_published_checksum_stops_the_download() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            drop(listener);
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbad")
                .await
                .unwrap();
        });
        let info = UpdateInfo {
            tag: "v1".into(),
            version: "1".into(),
            url: url.clone(),
            notes: String::new(),
            asset_name: Some("app.exe".into()),
            asset_url: Some(url.clone()),
            sha256_url: Some(url),
        };
        let dir = TempDir::new().unwrap();
        let err = download_update_inner(
            &info,
            &dir.path().join("app.exe"),
            Arc::new(AtomicBool::new(false)),
            false,
            |_, _| panic!("must not download"),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("published checksum"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn missing_checksum_and_untrusted_urls_are_rejected() {
        assert!(validate_download_url(
            "https://github.com/Regan/RiotMobile-2FA-RS/releases/download/v1.0.0/RiotMobile-2FA-RS.exe"
        )
        .is_ok());
        assert!(
            validate_download_url(
                "https://objects.githubusercontent.com/github-production-release-asset/123"
            )
            .is_ok()
        );
        assert!(validate_download_url("http://github.com/Regan/repo/app.exe").is_err());
        assert!(validate_download_url("https://evil.example.com/app.exe").is_err());

        let info = UpdateInfo {
            tag: "v1.0.0".into(),
            version: "1.0.0".into(),
            url: "https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v1.0.0".into(),
            notes: String::new(),
            asset_name: Some("RiotMobile-2FA-RS.exe".into()),
            asset_url: Some(
                "https://github.com/Regan/RiotMobile-2FA-RS/releases/download/v1.0.0/RiotMobile-2FA-RS.exe"
                    .into(),
            ),
            sha256_url: None,
        };
        let dir = TempDir::new().unwrap();
        let err = download_update(
            &info,
            &dir.path().join("app.exe"),
            Arc::new(AtomicBool::new(false)),
            |_, _| panic!("must not download without checksum"),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("SHA-256 checksum"));
    }

    #[test]
    fn native_swap_moves_rolls_back_and_cleans_old_files() {
        let dir = TempDir::new().unwrap();
        let exe = dir.path().join("RiotMobile-2FA-RS.exe");
        let staged = dir.path().join("RiotMobile-2FA-RS.exe.abc.new");
        fs::write(&exe, b"v1-binary").unwrap();
        fs::write(&staged, b"v2-binary").unwrap();

        let backup = swap_executable(&exe, &staged).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"v2-binary");
        assert_eq!(fs::read(&backup).unwrap(), b"v1-binary");
        assert!(!staged.exists());

        // Cleanup removes .old and legacy .update.bat siblings, keeping the live exe.
        let legacy_bat = dir.path().join("RiotMobile-2FA-RS.exe.update.bat");
        fs::write(&legacy_bat, b"@echo off").unwrap();
        cleanup_old_binaries_near(&exe);
        assert!(exe.exists());
        assert!(!backup.exists());
        assert!(!legacy_bat.exists());

        // Rollback preserves the live executable if the new staged binary is missing.
        let missing = dir.path().join("missing.new");
        assert!(swap_executable(&exe, &missing).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"v2-binary");

        // Stale temp installer directories are swept while unrelated folders stay intact.
        let stale_dir = dir.path().join("riotmobile2fa-update-abc123");
        let keep_dir = dir.path().join("unrelated-dir");
        fs::create_dir(&stale_dir).unwrap();
        fs::write(stale_dir.join("RiotMobile-2FA-RS-setup.exe"), b"setup").unwrap();
        fs::create_dir(&keep_dir).unwrap();
        cleanup_stale_update_dirs_in(dir.path());
        assert!(!stale_dir.exists());
        assert!(keep_dir.exists());
    }

    #[test]
    fn installed_vs_portable_asset_selection() {
        let dir = TempDir::new().unwrap();
        let exe = dir.path().join("RiotMobile-2FA-RS.exe");
        fs::write(&exe, b"exe").unwrap();
        assert!(!is_installed_copy(&exe));
        fs::write(dir.path().join("unins000.exe"), b"unins").unwrap();
        assert!(is_installed_copy(&exe));

        let assets = vec![
            serde_json::json!({
                "name": "RiotMobile-2FA-RS-setup.exe",
                "browser_download_url": "https://github.com/Regan/RiotMobile-2FA-RS/releases/download/v1.0.0/RiotMobile-2FA-RS-setup.exe"
            }),
            serde_json::json!({
                "name": "RiotMobile-2FA-RS-portable.exe",
                "browser_download_url": "https://github.com/Regan/RiotMobile-2FA-RS/releases/download/v1.0.0/RiotMobile-2FA-RS-portable.exe"
            }),
        ];
        assert_eq!(
            select_release_asset(&assets, true).unwrap().0,
            "RiotMobile-2FA-RS-setup.exe"
        );
        assert_eq!(
            select_release_asset(&assets, false).unwrap().0,
            "RiotMobile-2FA-RS-portable.exe"
        );

        // Older releases only shipped a single RiotMobile-2FA-RS.exe binary.
        let legacy_assets = vec![serde_json::json!({
            "name": "RiotMobile-2FA-RS.exe",
            "browser_download_url": "https://github.com/Regan/RiotMobile-2FA-RS/releases/download/v0.4.0/RiotMobile-2FA-RS.exe"
        })];
        assert_eq!(
            select_release_asset(&legacy_assets, false).unwrap().0,
            "RiotMobile-2FA-RS.exe"
        );
    }

    #[tokio::test]
    async fn updater_checks_downloads_and_verifies_sha256() {
        let payload = b"rust-gpui-binary-payload";
        let digest = data_encoding::HEXLOWER.encode(&Sha256::digest(payload));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let base_srv = base.clone();
        let digest_srv = digest.clone();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let (ctype, body): (&str, Vec<u8>) = match path {
                    "/releases/latest" => (
                        "application/json",
                        format!(
                            r#"{{"tag_name":"v9.9.9","body":"New release","assets":[
                                {{"name":"RiotMobile-2FA-RS.exe","browser_download_url":"{base_srv}/RiotMobile-2FA-RS.exe"}},
                                {{"name":"RiotMobile-2FA-RS.exe.sha256","browser_download_url":"{base_srv}/RiotMobile-2FA-RS.exe.sha256"}}
                            ]}}"#
                        )
                        .into_bytes(),
                    ),
                    "/RiotMobile-2FA-RS.exe.sha256" => {
                        ("text/plain", format!("{digest_srv}  RiotMobile-2FA-RS.exe\n").into_bytes())
                    }
                    "/RiotMobile-2FA-RS.exe" => ("application/octet-stream", payload.to_vec()),
                    _ => ("text/plain", b"not found".to_vec()),
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(&body).await.unwrap();
            }
        });

        let info = check_for_update_at(&format!("{base}/releases/latest"), "0.1.0")
            .await
            .unwrap()
            .expect("should detect v9.9.9 update");
        assert_eq!(info.version, "9.9.9");
        assert!(info.sha256_url.is_some());

        let dir = TempDir::new().unwrap();
        let exe = dir.path().join("RiotMobile-2FA-RS.exe");
        let mut last_done = 0u64;
        let downloaded = download_update_inner(
            &info,
            &exe,
            Arc::new(AtomicBool::new(false)),
            false,
            |done, _| last_done = done,
        )
        .await
        .unwrap();

        assert_eq!(fs::read(&downloaded).unwrap(), payload);
        assert_eq!(last_done, payload.len() as u64);
        server.await.unwrap();
    }
}
