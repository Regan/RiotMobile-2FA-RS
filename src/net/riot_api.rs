use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::DateTime;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, COOKIE, HeaderMap, HeaderValue, USER_AGENT,
};
use serde_json::{Value, json};
use url::Url;

use crate::core::auth_totp::{get_code, headers_indicate_cached, record_http_date};
use crate::core::debug_log::mask;
use crate::core::errors::ApiError;
use crate::version::{GITHUB_REPO, VERSION};

pub const SSO_COOKIE_NAMES: &[&str] = &["ssid", "clid", "csid", "tdid", "sub", "ccid", "asid"];
const JWT_EXPIRY_LEEWAY_SECS: i64 = 60;

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36";
const RSO_AUTH_UA: &str = "RiotGamesApi/26.3.0.0 rso-authenticator (Android;12.31;SKQ1.211019.001 test-keys;) ritoplus/5.3.0";

const ACCOUNT_PAGE_URL: &str = "https://account.riotgames.com/";
const ACCOUNT_USER_URL: &str = "https://account.riotgames.com/api/account/v1/user";
const MFA_FACTORS_URL: &str = "https://account.riotgames.com/api/mfa/v2/factors";
const MFA_ENABLE_URL: &str = "https://account.riotgames.com/api/mfa/v2/factors/riotmobile/enable";
const MFA_VERIFY_URL: &str = "https://api.account.riotgames.com/mfa/v1/factor/riotmobile/verify";
const MPS_REGISTER_MFA_URL: &str =
    "https://riot-geo.mps.si.riotgames.com/mps/v1/app/riotmobile-mfa/device";
const RSO_AUTHORIZE_URL: &str = "https://auth.riotgames.com/api/v1/authorization";
const TOTP_VERIFICATION_URL: &str =
    "https://authenticate.riotgames.com/api/v1/session/totp-verification";
const QR_SESSION_INFO_URL: &str = "https://authenticate.riotgames.com/api/v1/session/info";
const QR_SESSION_AUTH_URL: &str =
    "https://authenticate.riotgames.com/api/v1/session/authentication";

#[derive(Clone)]
pub struct RiotApiClient {
    http: reqwest::Client,
    no_redirect_http: reqwest::Client,
}

impl RiotApiClient {
    pub fn new() -> Result<Self> {
        crate::net::ensure_tls_provider();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .context("failed to initialize Riot HTTP client")?;
        let no_redirect_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
            .context("failed to initialize Riot non-redirect HTTP client")?;
        Ok(Self {
            http,
            no_redirect_http,
        })
    }

    pub async fn fetch_new_csrf_token(&self, cookies: &HashMap<String, String>) -> Result<String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            ACCEPT,
            HeaderValue::from_static(
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            ),
        );
        headers.insert(
            "accept-language",
            HeaderValue::from_static("en-US,en;q=0.9"),
        );
        headers.insert("cache-control", HeaderValue::from_static("no-cache"));
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
        insert_cookie_header(&mut headers, cookies)?;

        let resp = self
            .http
            .get(ACCOUNT_PAGE_URL)
            .headers(headers)
            .send()
            .await?;
        let text = check_response_text("GET", ACCOUNT_PAGE_URL, resp).await?;
        let marker = "<meta name='csrf-token' content='";
        let rest = text
            .split_once(marker)
            .map(|(_, r)| r)
            .or_else(|| {
                text.split_once("<meta name=\"csrf-token\" content=\"")
                    .map(|(_, r)| r)
            })
            .ok_or_else(|| {
                ApiError::simple("Could not locate csrf-token meta tag on Riot account page")
            })?;
        let token = rest
            .split(['\'', '"'])
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::simple("Empty csrf-token meta tag"))?;
        Ok(token.to_string())
    }

    pub async fn fetch_account_user(
        &self,
        cookies: &HashMap<String, String>,
        csrf_token: &str,
    ) -> Result<Value> {
        let headers = riot_account_headers(cookies, csrf_token)?;
        let resp = self
            .http
            .get(ACCOUNT_USER_URL)
            .headers(headers)
            .send()
            .await?;
        let text = check_response_text("GET", ACCOUNT_USER_URL, resp).await?;
        let json: Value =
            serde_json::from_str(&text).context("invalid JSON from account/v1/user")?;
        Ok(json)
    }

    pub async fn fetch_mfa_factors(
        &self,
        cookies: &HashMap<String, String>,
        csrf_token: &str,
    ) -> Result<Value> {
        let headers = riot_account_headers(cookies, csrf_token)?;
        let resp = self
            .http
            .get(MFA_FACTORS_URL)
            .headers(headers)
            .send()
            .await?;
        let text = check_response_text("GET", MFA_FACTORS_URL, resp).await?;
        let json: Value =
            serde_json::from_str(&text).context("invalid JSON from mfa/v2/factors")?;
        Ok(json)
    }

    pub async fn enable_mfa(
        &self,
        cookies: &HashMap<String, String>,
        csrf_token: &str,
    ) -> Result<String> {
        let headers = riot_account_headers(cookies, csrf_token)?;
        let resp = self
            .http
            .post(MFA_ENABLE_URL)
            .headers(headers)
            .send()
            .await?;
        let status = resp.status();
        let resp_headers = resp.headers().clone();
        let body = resp.text().await.unwrap_or_default();

        if !status.is_success() {
            return Err(ApiError::from_response(
                format!("Enable Riot Mobile MFA failed (HTTP {})", status.as_u16()),
                "POST",
                MFA_ENABLE_URL,
                status,
                &resp_headers,
                &body,
            )
            .into());
        }

        let secret = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| v.get("secret").and_then(Value::as_str).map(str::to_string))
            .filter(|s| !s.is_empty());

        match secret {
            Some(s) => Ok(s),
            None => Err(ApiError::from_response(
                "Riot returned no MFA secret — Riot Mobile MFA is likely already enabled on this account. Disable it at account.riotgames.com, then re-add.",
                "POST",
                MFA_ENABLE_URL,
                status,
                &resp_headers,
                &body,
            )
            .into()),
        }
    }

    pub async fn verify_mfa(&self, bearer_token: &str, seed: &str) -> Result<()> {
        let otp = get_code(seed)?;
        let resp = self
            .http
            .post(MFA_VERIFY_URL)
            .header(AUTHORIZATION, format!("Bearer {bearer_token}"))
            .header(CONTENT_TYPE, "application/json")
            .json(&json!({
                "device": "Redmi Note 12 Pro",
                "otp": otp,
            }))
            .send()
            .await?;
        let _ = check_response_text("POST", MFA_VERIFY_URL, resp).await?;
        Ok(())
    }

    pub async fn register_mfa_push_device(
        &self,
        access_token: &str,
        fcm_token: &str,
    ) -> Result<()> {
        tracing::debug!(
            "MPS register: access_token={} fcm_token={} -> PUT {}",
            mask(access_token),
            mask(fcm_token),
            MPS_REGISTER_MFA_URL
        );
        let resp = self
            .http
            .put(MPS_REGISTER_MFA_URL)
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json")
            .json(&json!({
                "device_token": fcm_token,
                "platform": "android",
                "locale": "en-US",
            }))
            .send()
            .await?;
        let status = resp.status();
        tracing::debug!("MPS register response: HTTP {}", status.as_u16());
        let _ = check_response_text("PUT", MPS_REGISTER_MFA_URL, resp).await?;
        Ok(())
    }

    /// Mints a fresh RSO access token from stored SSO cookies (requires `ssid`).
    /// Rotates SSO cookies and `sso_expires` in place on success; caller MUST persist `accounts.dat` immediately!
    pub async fn mint_access_token(
        &self,
        sso_cookies: &mut HashMap<String, String>,
        sso_expires: &mut Option<i64>,
    ) -> Result<Option<String>> {
        self.mint_access_token_at(RSO_AUTHORIZE_URL, sso_cookies, sso_expires)
            .await
    }

    pub async fn mint_access_token_at(
        &self,
        authorize_url: &str,
        sso_cookies: &mut HashMap<String, String>,
        sso_expires: &mut Option<i64>,
    ) -> Result<Option<String>> {
        if !sso_cookies.get("ssid").is_some_and(|v| !v.is_empty()) {
            return Ok(None);
        }

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
        insert_cookie_header(&mut headers, sso_cookies)?;

        let body = json!({
            "client_id": "ritoplus",
            "nonce": "1",
            "redirect_uri": "http://localhost/redirect",
            "response_type": "token id_token",
            "scope": "openid account link ban lol summoner offline_access riot://riot.authenticator/session.auth",
        });

        let resp = self
            .no_redirect_http
            .post(authorize_url)
            .headers(headers)
            .json(&body)
            .send()
            .await?;

        let status = resp.status();
        let resp_headers = resp.headers().clone();
        record_uncached_response_date(&resp_headers);
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(ApiError::from_response(
                format!("RSO reauth failed (HTTP {})", status.as_u16()),
                "POST",
                authorize_url,
                status,
                &resp_headers,
                &text,
            )
            .into());
        }

        let data: Value = serde_json::from_str(&text).context("invalid RSO reauth JSON")?;
        if data.get("type").and_then(Value::as_str) != Some("response") {
            // Session rejected — leave stored SSO cookies untouched.
            return Ok(None);
        }

        // Apply rotated Set-Cookie values for known SSO cookies (and refresh ssid expiry).
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mut rotated = Vec::new();
        let mut rotated_ssid = false;
        let mut parsed_ssid_exp = None;
        for val in resp_headers.get_all(reqwest::header::SET_COOKIE) {
            if let Ok(cookie_str) = val.to_str() {
                let (pair, attrs) = cookie_str.split_once(';').unwrap_or((cookie_str, ""));
                if let Some((name, value)) = pair.split_once('=') {
                    let name = name.trim();
                    let value = value.trim();
                    if SSO_COOKIE_NAMES.contains(&name) && !value.is_empty() {
                        sso_cookies.insert(name.to_string(), value.to_string());
                        rotated.push(name.to_string());
                        if name == "ssid" {
                            rotated_ssid = true;
                            if let Some(exp) = parse_set_cookie_expiry(attrs, now_secs) {
                                parsed_ssid_exp = Some(exp);
                            }
                        }
                    }
                }
            }
        }
        if let Some(exp) = parsed_ssid_exp {
            *sso_expires = Some(exp);
        } else if (rotated_ssid || data.pointer("/response/parameters/uri").is_some())
            && sso_expires.is_some_and(|exp| exp > 0 && exp < now_secs)
        {
            // Riot just accepted this SSO session; clear any stale past expiry timestamp.
            *sso_expires = None;
        }
        if !rotated.is_empty() {
            tracing::debug!("SSO cookies rotated");
        }

        let uri = data
            .pointer("/response/parameters/uri")
            .and_then(Value::as_str)
            .unwrap_or("");
        Ok(extract_access_token_from_uri(uri))
    }

    pub async fn qr_session_info(
        &self,
        access_token: &str,
        suuid: &str,
        cluster: &str,
    ) -> Result<Value> {
        let resp = self
            .http
            .get(QR_SESSION_INFO_URL)
            .query(&[("suuid", suuid), ("cluster", cluster)])
            .headers(rso_auth_headers(access_token)?)
            .send()
            .await?;
        let text = check_response_text("GET", QR_SESSION_INFO_URL, resp).await?;
        let data: Value = serde_json::from_str(&text).context("invalid QR session info JSON")?;
        Ok(data)
    }

    pub async fn qr_approve(
        &self,
        access_token: &str,
        suuid: &str,
        cluster: &str,
        remember: bool,
    ) -> Result<Value> {
        let resp = self
            .http
            .post(QR_SESSION_AUTH_URL)
            .headers(rso_auth_headers(access_token)?)
            .json(&json!({
                "suuid": suuid,
                "cluster": cluster,
                "remember": remember,
            }))
            .send()
            .await?;
        let text = check_response_text("POST", QR_SESSION_AUTH_URL, resp).await?;
        if text.trim().is_empty() {
            return Ok(json!({}));
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text })))
    }

    pub async fn respond_to_mfa(
        &self,
        suuid: &str,
        cluster: &str,
        puuid: &str,
        seed: &str,
        approve: bool,
    ) -> Result<u16> {
        let totp = get_code(seed)?;
        let resp = self
            .http
            .post(TOTP_VERIFICATION_URL)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json")
            .json(&json!({
                "suuid": suuid,
                "cluster": cluster,
                "puuid": puuid,
                "totp": totp,
                "action": if approve { "approve" } else { "deny" },
                "known_value": Value::Null,
            }))
            .send()
            .await?;
        let status = resp.status();
        let _ = check_response_text("POST", TOTP_VERIFICATION_URL, resp).await?;
        Ok(status.as_u16())
    }

    /// Resolves `(lat, lon)` to `"City, Country"` via OpenStreetMap Nominatim.
    pub async fn reverse_geocode(&self, lat: &str, lon: &str) -> Option<String> {
        let user_agent = format!("RiotMobile-2FA-RS/{VERSION} (+https://github.com/{GITHUB_REPO})");
        let resp = self
            .http
            .get("https://nominatim.openstreetmap.org/reverse")
            .query(&[
                ("lat", lat),
                ("lon", lon),
                ("format", "json"),
                ("zoom", "10"),
            ])
            .header(USER_AGENT, user_agent)
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let data: Value = resp.json().await.ok()?;
        let addr = data.get("address")?.as_object()?;
        let city = ["city", "town", "village", "county", "state"]
            .into_iter()
            .find_map(|k| addr.get(k).and_then(Value::as_str))
            .filter(|s| !s.is_empty());
        let country = addr
            .get("country")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        match (city, country) {
            (Some(c), Some(co)) => Some(format!("{c}, {co}")),
            (Some(c), None) => Some(c.to_string()),
            (None, Some(co)) => Some(co.to_string()),
            (None, None) => None,
        }
    }
}

pub fn riot_id_from_user(data: &Value) -> String {
    let gn = data.pointer("/alias/game_name").and_then(Value::as_str);
    let tl = data.pointer("/alias/tag_line").and_then(Value::as_str);
    match (gn, tl) {
        (Some(g), Some(t)) if !g.is_empty() && !t.is_empty() => format!("{g}#{t}"),
        (Some(g), _) if !g.is_empty() => g.to_string(),
        _ => data
            .get("username")
            .or_else(|| data.get("sub"))
            .and_then(Value::as_str)
            .unwrap_or("Unknown")
            .to_string(),
    }
}

pub fn puuid_from_user(data: &Value) -> Option<String> {
    data.get("puuid")
        .or_else(|| data.get("sub"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn is_email_mfa_enabled(factors: &Value) -> bool {
    let items = factors
        .as_array()
        .or_else(|| factors.get("factors").and_then(Value::as_array));
    let Some(items) = items else {
        return false;
    };
    items.iter().any(|f| {
        f.get("factor").and_then(Value::as_str) == Some("email")
            && f.get("status").and_then(Value::as_str) == Some("enabled")
    })
}

pub fn is_valid_jwt(token: &str) -> bool {
    let mut parts = token.split('.');
    let Some(_) = parts.next() else { return false };
    let Some(payload_b64) = parts.next() else {
        return false;
    };
    let Some(_) = parts.next() else { return false };
    if parts.next().is_some() {
        return false;
    }
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload_b64.trim_end_matches('=')) else {
        return false;
    };
    let Ok(payload) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    if let Some(exp) = payload.get("exp").and_then(Value::as_i64) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        if exp <= now + JWT_EXPIRY_LEEWAY_SECS {
            return false;
        }
    }
    true
}

/// Parses `Max-Age` (preferred per RFC 6265) or `Expires` from a `Set-Cookie` attribute list.
fn parse_set_cookie_expiry(attrs: &str, now_secs: i64) -> Option<i64> {
    let mut expires_ts = None;
    for part in attrs.split(';') {
        let Some((raw_k, raw_v)) = part.split_once('=') else {
            continue;
        };
        let k = raw_k.trim();
        let v = raw_v.trim();
        if k.eq_ignore_ascii_case("max-age")
            && let Ok(secs) = v.parse::<i64>()
        {
            return (secs > 0).then(|| now_secs.saturating_add(secs));
        }
        if k.eq_ignore_ascii_case("expires") {
            let normalized = normalize_cookie_date(v);
            if let Ok(dt) = DateTime::parse_from_rfc2822(&normalized) {
                let ts = dt.timestamp();
                if ts > 0 {
                    expires_ts = Some(ts);
                }
            }
        }
    }
    expires_ts
}

/// Converts legacy Netscape cookie dates (`Wed, 09-Jun-2030 10:18:14 GMT`) into RFC 2822.
fn normalize_cookie_date(raw: &str) -> String {
    let mut parts: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
    if parts.len() >= 2 && parts[1].contains('-') {
        let hyphen_parts: Vec<String> = parts[1].split('-').map(str::to_string).collect();
        if hyphen_parts.len() == 3 {
            parts.splice(1..=1, hyphen_parts);
        }
    }
    parts.join(" ")
}

/// Extracts `(suuid, cluster)` from a scanned Riot QR string (either URL or `suuid:cluster`).
pub fn parse_qr_login(text: &str) -> Option<(String, String)> {
    let s = text.trim();
    if s.starts_with("http://") || s.starts_with("https://") {
        let parsed = Url::parse(s).ok()?;
        let mut suuid = None;
        let mut cluster = None;
        for (k, v) in parsed.query_pairs() {
            if k == "suuid" && !v.is_empty() {
                suuid = Some(v.into_owned());
            } else if k == "cluster" && !v.is_empty() {
                cluster = Some(v.into_owned());
            }
        }
        return Some((suuid?, cluster?));
    }
    if let Some((suuid, cluster)) = s.split_once(':') {
        let a = suuid.trim();
        let b = cluster.trim();
        if !a.is_empty() && !b.is_empty() {
            return Some((a.to_string(), b.to_string()));
        }
    }
    None
}

fn extract_access_token_from_uri(uri: &str) -> Option<String> {
    let (_, after) = uri.split_once("access_token=")?;
    let token = after.split('&').next()?;
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn insert_cookie_header(headers: &mut HeaderMap, cookies: &HashMap<String, String>) -> Result<()> {
    let joined: Vec<String> = cookies
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if !joined.is_empty() {
        let header_val = HeaderValue::from_str(&joined.join("; "))
            .context("invalid characters in cookie header")?;
        headers.insert(COOKIE, header_val);
    }
    Ok(())
}

fn riot_account_headers(cookies: &HashMap<String, String>, csrf_token: &str) -> Result<HeaderMap> {
    let mut h = HeaderMap::new();
    h.insert(ACCEPT, HeaderValue::from_static("application/json"));
    h.insert(
        "accept-language",
        HeaderValue::from_static("en-US,en;q=0.9"),
    );
    h.insert("cache-control", HeaderValue::from_static("no-cache"));
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(
        "csrf-token",
        HeaderValue::from_str(csrf_token).context("invalid csrf-token header")?,
    );
    h.insert(
        "origin",
        HeaderValue::from_static("https://account.riotgames.com"),
    );
    h.insert("pragma", HeaderValue::from_static("no-cache"));
    h.insert(
        "referer",
        HeaderValue::from_static("https://account.riotgames.com/"),
    );
    h.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
    insert_cookie_header(&mut h, cookies)?;
    Ok(h)
}

fn rso_auth_headers(access_token: &str) -> Result<HeaderMap> {
    let mut h = HeaderMap::new();
    h.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {access_token}")).context("invalid bearer token")?,
    );
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(ACCEPT, HeaderValue::from_static("application/json"));
    h.insert(USER_AGENT, HeaderValue::from_static(RSO_AUTH_UA));
    Ok(h)
}

fn record_uncached_response_date(headers: &HeaderMap) {
    let age = headers.get("age").and_then(|v| v.to_str().ok());
    let cache_control = headers
        .get(reqwest::header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok());
    if !headers_indicate_cached(age, cache_control)
        && let Some(date) = headers
            .get(reqwest::header::DATE)
            .and_then(|v| v.to_str().ok())
    {
        record_http_date(date);
    }
}

async fn check_response_text(method: &str, url: &str, resp: reqwest::Response) -> Result<String> {
    let status = resp.status();
    let headers = resp.headers().clone();
    record_uncached_response_date(&headers);
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(ApiError::from_response(
            format!("Riot API request failed (HTTP {})", status.as_u16()),
            method,
            url,
            status,
            &headers,
            &body,
        )
        .into());
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parse_qr_login_variants() {
        assert_eq!(
            parse_qr_login("https://authenticate.riotgames.com/qr?suuid=abc&cluster=na"),
            Some(("abc".into(), "na".into()))
        );
        assert_eq!(
            parse_qr_login("  suuid-1 : euw1 "),
            Some(("suuid-1".into(), "euw1".into()))
        );
        assert_eq!(parse_qr_login("random text"), None);
    }

    #[test]
    fn jwt_leeway_and_cookie_expiry_parsing() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let make_jwt = |exp: i64| {
            let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{exp}}}"#));
            format!("hdr.{payload}.sig")
        };
        assert!(!is_valid_jwt(&make_jwt(now + 30)));
        assert!(is_valid_jwt(&make_jwt(now + 120)));

        assert_eq!(
            parse_set_cookie_expiry(" Path=/; Max-Age=3600; HttpOnly", 1_000),
            Some(4_600)
        );
        assert_eq!(
            parse_set_cookie_expiry(" Expires=Sat, 02-Jan-2027 00:00:00 GMT; Path=/", 1_000),
            Some(1_798_848_000)
        );
        // Max-Age wins over Expires per RFC 6265.
        assert_eq!(
            parse_set_cookie_expiry(" Expires=Sat, 02-Jan-2027 00:00:00 GMT; Max-Age=600", 1_000),
            Some(1_600)
        );
    }

    #[tokio::test]
    async fn mint_access_token_rotates_sso_and_preserves_on_rejection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Request 1: valid response rotating ssid + Max-Age
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"type":"response","response":{"parameters":{"uri":"http://localhost/redirect#access_token=NEW_JWT_123&expires_in=3600"}}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: ssid=ROTATED_SSID; Path=/; Max-Age=86400; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            drop(sock);

            // Request 2: auth rejected — must NOT overwrite stored ssid or expiry
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut buf).await;
            let body2 = r#"{"type":"auth"}"#;
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: ssid=SIGNED_OUT_SSID; Path=/; Max-Age=10\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body2.len(),
                body2
            );
            sock.write_all(resp2.as_bytes()).await.unwrap();
        });

        let api = RiotApiClient::new().unwrap();
        let url = format!("http://{addr}/api/v1/authorization");
        let mut sso = HashMap::from([("ssid".into(), "INITIAL_SSID".into())]);
        let mut sso_expires = Some(100);

        let tok = api
            .mint_access_token_at(&url, &mut sso, &mut sso_expires)
            .await
            .unwrap();
        assert_eq!(tok.as_deref(), Some("NEW_JWT_123"));
        assert_eq!(sso.get("ssid").map(String::as_str), Some("ROTATED_SSID"));
        let rotated_exp = sso_expires.expect("Max-Age must refresh sso_expires");
        assert!(rotated_exp > 1_700_000_000);

        let tok2 = api
            .mint_access_token_at(&url, &mut sso, &mut sso_expires)
            .await
            .unwrap();
        assert_eq!(tok2, None);
        assert_eq!(sso.get("ssid").map(String::as_str), Some("ROTATED_SSID"));
        assert_eq!(sso_expires, Some(rotated_exp));

        server.await.unwrap();
    }
}
