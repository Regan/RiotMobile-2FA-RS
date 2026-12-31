//! Zero-bundle Riot login via the user's installed Edge / Chrome / Brave browser
//! and native Rust Chrome DevTools Protocol (CDP) cookie polling.
//!
//! Never passes `--enable-automation` and never enables `Runtime.enable`.
//! The user signs in interactively (including any CAPTCHA / email 2FA); we only
//! observe the browser cookie jar over CDP until `ssid` + `a12l-csrf-prod` appear.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER, RegGetValueW, RRF_RT_REG_SZ};
use windows::core::HSTRING;

use crate::net::riot_api::SSO_COOKIE_NAMES;

const RIOT_ACCOUNT_URL: &str = "https://account.riotgames.com/";

// Same minimal, non-invasive `#rememberme` checkbox script as reference `patchright_login.py`.
const REMEMBER_ME_JS: &str = r#"
(() => {
  if (window.top !== window || window.__rso_remember) return;
  window.__rso_remember = true;
  let tries = 0;
  const timer = setInterval(() => {
    if (tries >= 40) return clearInterval(timer);
    const el = document.getElementById('rememberme');
    if (!el || el.checked) return;
    if (el.closest('[data-testid="mfa-rememberme-checkbox"]')) return;
    tries++;
    el.click();
  }, 500);
})();
"#;

#[derive(Debug, Clone)]
pub struct CapturedLoginSession {
    pub cookies: HashMap<String, String>,
    pub sso: HashMap<String, String>,
    pub sso_expires: Option<i64>,
    pub csrf: Option<String>,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Discovers an installed Chromium-based browser on Windows (Edge -> Chrome -> Brave).
pub fn find_chromium_browser(custom_path: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }

    // 1. Check Windows App Paths registry keys
    for exe in ["msedge.exe", "chrome.exe", "brave.exe"] {
        if let Some(path) = query_app_path_registry(exe) {
            if path.is_file() {
                return Some(path);
            }
        }
    }

    // 2. Check standard install directories
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let pfx86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);

    let candidates = [
        (pfx86.as_deref(), r"Microsoft\Edge\Application\msedge.exe"),
        (pf.as_deref(), r"Microsoft\Edge\Application\msedge.exe"),
        (pf.as_deref(), r"Google\Chrome\Application\chrome.exe"),
        (pfx86.as_deref(), r"Google\Chrome\Application\chrome.exe"),
        (local.as_deref(), r"Google\Chrome\Application\chrome.exe"),
        (pf.as_deref(), r"BraveSoftware\Brave-Browser\Application\brave.exe"),
        (local.as_deref(), r"BraveSoftware\Brave-Browser\Application\brave.exe"),
    ];

    for (base, rel) in candidates {
        if let Some(dir) = base {
            let full = dir.join(rel);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn query_app_path_registry(exe_name: &str) -> Option<PathBuf> {
    let subkey = HSTRING::from(format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}"
    ));
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = [0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                &subkey,
                None,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status.is_ok() && size >= 2 {
            let len = (size as usize / 2).saturating_sub(1);
            let path_str = String::from_utf16_lossy(&buf[..len]);
            let trimmed = path_str.trim().trim_matches('"');
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
        }
    }
    None
}

/// Launches the user's browser in an isolated profile and polls CDP `Storage.getCookies`
/// until Riot authentication completes or the window is closed / cancelled / timed out.
pub async fn capture_riot_login(
    custom_browser_path: Option<&str>,
    auto_tick_rememberme: bool,
    cancelled: Arc<AtomicBool>,
    timeout: Duration,
) -> Result<Option<CapturedLoginSession>> {
    let browser = find_chromium_browser(custom_browser_path).ok_or_else(|| {
        anyhow!(
            "Could not find Microsoft Edge, Google Chrome, or Brave on this PC. \
             Install Edge/Chrome or set `custom_browser_path` in settings.json."
        )
    })?;

    let temp_dir = std::env::temp_dir().join(format!(
        "riotmobile2fa_login_{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&temp_dir).context("failed to create temporary browser profile")?;
    let _temp_guard = TempDirGuard(temp_dir.clone());

    tracing::debug!("Launching login browser: {}", browser.display());
    let mut child = Command::new(&browser)
        .arg(format!("--user-data-dir={}", temp_dir.display()))
        .arg("--remote-debugging-port=0")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-sync")
        .arg("--window-size=520,760")
        .arg(format!("--app={RIOT_ACCOUNT_URL}"))
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("failed to launch browser {}", browser.display()))?;

    // Wait up to 15s for Chromium to write DevToolsActivePort
    let ws_url = wait_for_devtools_ws(&temp_dir, &mut child, &cancelled, Duration::from_secs(15))
        .await?;
    let Some(ws_url) = ws_url else {
        let _ = child.kill().await;
        return Ok(None);
    };

    tracing::debug!("Connected to browser CDP endpoint");
    let (mut ws, _) = connect_async(&ws_url)
        .await
        .context("failed to connect to browser CDP WebSocket")?;

    let mut next_id: u64 = 1;

    // Optionally attach to the page target to auto-tick `#rememberme` (without Runtime.enable!)
    if auto_tick_rememberme {
        if let Ok(resp) = cdp_call(&mut ws, &mut next_id, "Target.getTargets", json!({}), None).await {
            if let Some(target_id) = resp
                .pointer("/result/targetInfos")
                .and_then(Value::as_array)
                .and_then(|arr| {
                    arr.iter().find(|t| {
                        t.get("type").and_then(Value::as_str) == Some("page")
                    })
                })
                .and_then(|t| t.get("targetId").and_then(Value::as_str))
            {
                if let Ok(attach) = cdp_call(
                    &mut ws,
                    &mut next_id,
                    "Target.attachToTarget",
                    json!({ "targetId": target_id, "flatten": true }),
                    None,
                )
                .await
                {
                    if let Some(sid) = attach
                        .pointer("/result/sessionId")
                        .and_then(Value::as_str)
                    {
                        let _ = cdp_call(&mut ws, &mut next_id, "Page.enable", json!({}), Some(sid)).await;
                        let _ = cdp_call(
                            &mut ws,
                            &mut next_id,
                            "Page.addScriptToEvaluateOnNewDocument",
                            json!({ "source": REMEMBER_ME_JS }),
                            Some(sid),
                        )
                        .await;
                        // Reload or navigate once so the script runs cleanly on the login page
                        let _ = cdp_call(
                            &mut ws,
                            &mut next_id,
                            "Page.navigate",
                            json!({ "url": RIOT_ACCOUNT_URL }),
                            Some(sid),
                        )
                        .await;
                    }
                }
            }
        }
    }

    let deadline = Instant::now() + timeout;
    let result = loop {
        tokio::time::sleep(Duration::from_millis(1200)).await;

        if cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
            break Ok(None);
        }

        if let Ok(Some(_status)) = child.try_wait() {
            // Browser closed by user
            break Ok(None);
        }

        // Check if any page target is still open (handles Edge background processes)
        let targets_resp = match cdp_call(&mut ws, &mut next_id, "Target.getTargets", json!({}), None).await {
            Ok(v) => v,
            Err(_) => break Ok(None),
        };
        let has_page = targets_resp
            .pointer("/result/targetInfos")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .any(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            });
        if !has_page {
            break Ok(None);
        }

        // Poll cookies directly from browser storage (never touches the DOM)
        let cookies_resp = match cdp_call(&mut ws, &mut next_id, "Storage.getCookies", json!({}), None).await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Some(cookies_arr) = cookies_resp
            .pointer("/result/cookies")
            .and_then(Value::as_array)
        else {
            continue;
        };

        let acc = jar_for_host(cookies_arr, "account.riotgames.com");
        let auth = jar_for_host(cookies_arr, "auth.riotgames.com");

        if auth.get("ssid").is_some_and(|v| !v.is_empty())
            && acc.get("a12l-csrf-prod").is_some_and(|v| !v.is_empty())
        {
            let sso: HashMap<String, String> = SSO_COOKIE_NAMES
                .iter()
                .filter_map(|&k| auth.get(k).filter(|v| !v.is_empty()).map(|v| (k.to_string(), v.clone())))
                .collect();
            let sso_expires = cookie_expiry(cookies_arr, "auth.riotgames.com", "ssid");
            let csrf = acc.get("a12l-csrf-prod").cloned();
            break Ok(Some(CapturedLoginSession {
                cookies: acc,
                sso,
                sso_expires,
                csrf,
            }));
        }
    };

    // Cleanly close browser
    let _ = cdp_call(&mut ws, &mut next_id, "Browser.close", json!({}), None).await;
    let _ = ws.close(None).await;
    let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    let _ = child.kill().await;

    result
}

async fn wait_for_devtools_ws(
    temp_dir: &Path,
    child: &mut tokio::process::Child,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<Option<String>> {
    let port_file = temp_dir.join("DevToolsActivePort");
    let deadline = Instant::now() + timeout;

    while Instant::now() < deadline {
        if cancelled.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if let Ok(Some(_)) = child.try_wait() {
            return Ok(None);
        }
        if let Ok(content) = std::fs::read_to_string(&port_file) {
            let mut lines = content.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                let port = port.trim();
                let path = path.trim();
                if !port.is_empty() && path.starts_with('/') {
                    return Ok(Some(format!("ws://127.0.0.1:{port}{path}")));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }

    Err(anyhow!(
        "Timed out waiting for browser remote debugging endpoint. \
         Ensure no security policy blocks `--remote-debugging-port`."
    ))
}

async fn cdp_call<S>(
    ws: &mut S,
    next_id: &mut u64,
    method: &str,
    params: Value,
    session_id: Option<&str>,
) -> Result<Value>
where
    S: StreamExt<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>
        + SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let id = *next_id;
    *next_id += 1;

    let mut req = json!({
        "id": id,
        "method": method,
        "params": params,
    });
    if let Some(sid) = session_id {
        req["sessionId"] = Value::String(sid.to_string());
    }

    ws.send(Message::Text(req.to_string().into())).await?;

    let read_fut = async {
        while let Some(msg) = ws.next().await {
            let msg = msg?;
            if let Message::Text(txt) = msg {
                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                    if v.get("id").and_then(Value::as_u64) == Some(id) {
                        return Ok(v);
                    }
                }
            }
        }
        Err(anyhow!("CDP WebSocket closed"))
    };

    tokio::time::timeout(Duration::from_secs(10), read_fut)
        .await
        .context("CDP call timed out")?
}

fn domain_matches(cookie_domain: &str, host: &str) -> bool {
    let d = cookie_domain.trim_start_matches('.');
    !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
}

fn jar_for_host(cookies: &[Value], host: &str) -> HashMap<String, String> {
    let mut relevant: Vec<(&str, &str, usize)> = cookies
        .iter()
        .filter_map(|c| {
            let domain = c.get("domain").and_then(Value::as_str).unwrap_or("");
            if !domain_matches(domain, host) {
                return None;
            }
            let name = c.get("name").and_then(Value::as_str)?;
            let value = c.get("value").and_then(Value::as_str)?;
            Some((name, value, domain.trim_start_matches('.').len()))
        })
        .collect();

    // Sort shortest domain first so more specific host cookies overwrite broader ones
    relevant.sort_by_key(|(_, _, len)| *len);
    let mut jar = HashMap::new();
    for (k, v, _) in relevant {
        jar.insert(k.to_string(), v.to_string());
    }
    jar
}

fn cookie_expiry(cookies: &[Value], host: &str, name: &str) -> Option<i64> {
    for c in cookies {
        if c.get("name").and_then(Value::as_str) == Some(name) {
            let domain = c.get("domain").and_then(Value::as_str).unwrap_or("");
            if domain_matches(domain, host) {
                if let Some(exp) = c.get("expires").and_then(Value::as_f64) {
                    if exp > 0.0 {
                        return Some(exp as i64);
                    }
                }
                return None;
            }
        }
    }
    None
}
