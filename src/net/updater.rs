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

use crate::version::{GITHUB_REPO, VERSION};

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
    Version::parse(cleaned).ok().or_else(|| {
        let mut parts: Vec<u64> = cleaned
            .split(['-', '+'])
            .next()?
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect();
        while parts.len() < 3 {
            parts.push(0);
        }
        Some(Version::new(parts[0], parts[1], parts[2]))
    })
}

pub async fn check_for_update() -> Option<UpdateInfo> {
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    check_for_update_at(&api_url, VERSION).await
}

pub async fn check_for_update_at(api_url: &str, current_version: &str) -> Option<UpdateInfo> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("RiotMobile-2FA-RS-Updater")
        .build()
        .ok()?;
    let resp = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let release: Value = resp.json().await.ok()?;
    let tag = release.get("tag_name").and_then(Value::as_str)?.to_string();
    let latest_ver = parse_version(&tag)?;
    let curr_ver = parse_version(current_version)?;
    if latest_ver <= curr_ver {
        return None;
    }

    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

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

    let chosen =
        find_asset(&|n| n.ends_with("-setup.exe")).or_else(|| find_asset(&|n| n.ends_with(".exe")));

    let sha256_url = chosen.as_ref().and_then(|(name, _)| {
        let target_sha = format!("{}.sha256", name.to_ascii_lowercase());
        find_asset(&|n| n == target_sha).map(|(_, url)| url)
    });

    Some(UpdateInfo {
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
    })
}

/// Downloads an update asset with progress reporting, cancellation, and optional SHA-256 verification.
pub async fn download_update(
    info: &UpdateInfo,
    target_exe: &Path,
    cancelled: Arc<AtomicBool>,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf> {
    let asset_url = info
        .asset_url
        .as_deref()
        .ok_or_else(|| anyhow!("release contains no downloadable Windows executable"))?;
    let is_installer = info
        .asset_name
        .as_deref()
        .is_some_and(|n| n.to_ascii_lowercase().ends_with("-setup.exe"));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .user_agent("RiotMobile-2FA-RS-Updater")
        .build()?;

    let expected_sha256 = if let Some(sha_url) = info.sha256_url.as_deref() {
        fetch_expected_sha256(&client, sha_url).await.ok()
    } else {
        None
    };

    let dest_path = if is_installer {
        let dir = std::env::temp_dir().join(format!(
            "riotmobile2fa-update-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir)?;
        dir.join(
            info.asset_name
                .as_deref()
                .unwrap_or("RiotMobile-2FA-RS-Setup.exe"),
        )
    } else {
        let mut s = target_exe.as_os_str().to_os_string();
        s.push(".new");
        PathBuf::from(s)
    };

    let result = (async {
        let resp = client.get(asset_url).send().await?.error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        let mut stream = resp.bytes_stream();
        let mut file = File::create(&dest_path)?;
        let mut hasher = Sha256::new();
        let mut done: u64 = 0;

        while let Some(chunk) = stream.next().await {
            if cancelled.load(Ordering::Relaxed) {
                return Err(anyhow!("Update download cancelled"));
            }
            let bytes = chunk?;
            file.write_all(&bytes)?;
            hasher.update(&bytes);
            done += bytes.len() as u64;
            on_progress(done, total);
        }
        file.flush()?;
        file.sync_all()?;

        if total > 0 && done < total {
            return Err(anyhow!("Download incomplete ({done} of {total} bytes)"));
        }

        if let Some(expected) = expected_sha256 {
            let actual = data_encoding::HEXLOWER.encode(&hasher.finalize());
            if actual != expected {
                return Err(anyhow!(
                    "SHA-256 verification failed (expected {expected}, got {actual})"
                ));
            }
        }
        Ok(dest_path.clone())
    })
    .await;

    if result.is_err() {
        let _ = fs::remove_file(&dest_path);
        if is_installer && let Some(parent) = dest_path.parent() {
            let _ = fs::remove_dir(parent);
        }
    }

    result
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

/// Launches the downloaded installer or performs a silent portable `.exe` swap & relaunch.
pub fn launch_swap(new_path: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let name_lower = new_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if name_lower.ends_with("-setup.exe") {
        Command::new(new_path)
            .spawn()
            .with_context(|| format!("failed to start installer {}", new_path.display()))?;
        return Ok(());
    }

    let current_exe = std::env::current_exe().context("cannot determine current executable")?;
    let mut bat_os = current_exe.as_os_str().to_os_string();
    bat_os.push(".update.bat");
    let bat_path = PathBuf::from(bat_os);

    let target = current_exe.display();
    let src = new_path.display();
    let script = format!(
        "@echo off\r\n\
        :waitdel\r\n\
        ping 127.0.0.1 -n 2 >nul\r\n\
        del \"{target}\" >nul 2>&1\r\n\
        if exist \"{target}\" goto waitdel\r\n\
        :domove\r\n\
        move /y \"{src}\" \"{target}\" >nul 2>&1\r\n\
        if not exist \"{target}\" ( ping 127.0.0.1 -n 2 >nul & goto domove )\r\n\
        start \"\" \"{target}\"\r\n\
        del \"%~f0\"\r\n"
    );
    fs::write(&bat_path, script)?;

    Command::new("cmd")
        .args(["/c", &bat_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("failed to launch update swap script")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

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
            .expect("should detect v9.9.9 update");
        assert_eq!(info.version, "9.9.9");
        assert!(info.sha256_url.is_some());

        let dir = TempDir::new().unwrap();
        let exe = dir.path().join("RiotMobile-2FA-RS.exe");
        let mut last_done = 0u64;
        let downloaded =
            download_update(&info, &exe, Arc::new(AtomicBool::new(false)), |done, _| {
                last_done = done
            })
            .await
            .unwrap();

        assert_eq!(fs::read(&downloaded).unwrap(), payload);
        assert_eq!(last_done, payload.len() as u64);
        server.await.unwrap();
    }
}
