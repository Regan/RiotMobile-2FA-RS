use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE};
use p256::SecretKey;
use p256::elliptic_curve::Generate;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::EncodePrivateKey;
use prost::Message;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::core::auth_totp::record_server_unix_ms;
use crate::core::models::{
    FcmCredentials, FcmGcmCredentials, FcmInstallation, FcmKeys, FcmRegistration, FcmSection,
    FcmStoredConfig,
};
use crate::net::fcm::proto::{
    AndroidCheckinProto, AndroidCheckinRequest, AndroidCheckinResponse, CHANNEL_STABLE,
    ChromeBuildProto, DEVICE_CHROME_BROWSER, PLATFORM_LINUX,
};

pub const FIREBASE_PROJECT_ID: &str = "leagueconnect-1f13a";
pub const FIREBASE_APP_ID: &str = "1:595870631183:android:cdbf60becd73557e";
pub const FIREBASE_API_KEY: &str = "AIzaSyCxhfh9jZtDD2KBUUO6d7HySuzG4xjdR4o";
pub const FIREBASE_SENDER_ID: &str = "595870631183";
pub const ANDROID_PACKAGE: &str = "com.riotgames.mobile.leagueconnect";
pub const ANDROID_CERT_SHA1: &str = "BB8C141D6E2CCE36551021FB3CD05188EF4D03F2";

const GCM_CHECKIN_URL: &str = "https://android.clients.google.com/checkin";
const GCM_REGISTER_URL: &str = "https://android.clients.google.com/c2dm/register3";
const GCM_SERVER_KEY_B64: &str =
    "BDOU99-h67HcA6JeFXHbSNMu7e2yNNu3RzoMj8TM4W88jITfq7ZmPvIM1Iv-4_l2LxQcYwhqby2xGpWwzjfAnG4";
const FCM_SEND_URL: &str = "https://fcm.googleapis.com/fcm/send/";
const FCM_INSTALLATION_BASE: &str = "https://firebaseinstallations.googleapis.com/v1/";
const FCM_REGISTRATION_BASE: &str = "https://fcmregistrations.googleapis.com/v1/";
const AUTH_VERSION: &str = "FIS_v2";
const SDK_VERSION: &str = "w:0.6.6";
pub const CHROME_VERSION: &str = "94.0.4606.51";

fn build_gcm_http_client() -> Result<reqwest::Client> {
    crate::net::ensure_tls_provider();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .context("failed to build GCM HTTP client")
}

fn build_firebase_http_client() -> Result<reqwest::Client> {
    crate::net::ensure_tls_provider();
    let mut default_headers = HeaderMap::new();
    default_headers.insert(
        "X-Android-Package",
        HeaderValue::from_static(ANDROID_PACKAGE),
    );
    default_headers.insert(
        "X-Android-Cert",
        HeaderValue::from_static(ANDROID_CERT_SHA1),
    );

    reqwest::Client::builder()
        .default_headers(default_headers)
        .timeout(Duration::from_secs(12))
        .build()
        .context("failed to build Firebase HTTP client")
}

#[derive(Debug)]
enum CheckinFailure {
    /// Stored GCM credentials were permanently rejected (e.g. HTTP 401/403).
    Rejected(anyhow::Error),
    /// Transient transport, timeout, or server error — preserve stored credentials and retry later.
    Transient(anyhow::Error),
}

impl CheckinFailure {
    fn into_error(self) -> anyhow::Error {
        match self {
            CheckinFailure::Rejected(e) | CheckinFailure::Transient(e) => e,
        }
    }
}

/// Checks in existing credentials with Google GCM, or performs a full GCM + FCM registration.
/// Never replaces stored credentials on transient network/5xx errors; only mints a fresh device
/// when no credentials exist or Google explicitly rejects the stored ones.
/// Returns `(credentials, did_register_new)`.
pub async fn checkin_or_register(
    existing: Option<FcmCredentials>,
) -> Result<(FcmCredentials, bool)> {
    let gcm_client = build_gcm_http_client()?;
    let firebase_client = build_firebase_http_client()?;

    if let Some(creds) = existing
        && let (Ok(android_id), Ok(sec_token)) = (
            creds.gcm.android_id.parse::<i64>(),
            creds.gcm.security_token.parse::<u64>(),
        )
    {
        match gcm_check_in(&gcm_client, Some(android_id), Some(sec_token)).await {
            Ok(_) => {
                tracing::debug!("FCM checkin succeeded with stored credentials");
                return Ok((creds, false));
            }
            Err(CheckinFailure::Transient(err)) => {
                tracing::warn!(
                    "FCM checkin hit a transient network/server error; keeping stored device credentials"
                );
                return Err(err);
            }
            Err(CheckinFailure::Rejected(_)) => {
                tracing::warn!("Stored FCM credentials were rejected; registering fresh device");
            }
        }
    }

    let fresh = register_fresh(&gcm_client, &firebase_client).await?;
    Ok((fresh, true))
}

async fn register_fresh(
    gcm_client: &reqwest::Client,
    firebase_client: &reqwest::Client,
) -> Result<FcmCredentials> {
    let keys = generate_keys()?;
    let (android_id, security_token) = gcm_check_in(gcm_client, None, None)
        .await
        .map_err(CheckinFailure::into_error)?;
    let gcm = gcm_register(gcm_client, android_id, security_token).await?;
    let installation = fcm_install(firebase_client).await?;
    let registration = fcm_register(firebase_client, &gcm, &installation, &keys).await?;

    Ok(FcmCredentials {
        gcm,
        keys,
        fcm: FcmSection {
            registration,
            installation: Some(installation),
            extra: HashMap::new(),
        },
        config: Some(FcmStoredConfig {
            bundle_id: Some(ANDROID_PACKAGE.to_string()),
            project_id: Some(FIREBASE_PROJECT_ID.to_string()),
            vapid_key: Some(GCM_SERVER_KEY_B64.to_string()),
            extra: HashMap::new(),
        }),
        extra: HashMap::new(),
    })
}

fn generate_keys() -> Result<FcmKeys> {
    let sk = SecretKey::generate();
    let pk_bytes = sk.public_key().to_sec1_point(false);
    let pkcs8_der = sk
        .to_pkcs8_der()
        .map_err(|e| anyhow!("PKCS#8 encode failed: {e}"))?;

    let mut secret = [0u8; 16];
    rand::fill(&mut secret);

    Ok(FcmKeys {
        public: URL_SAFE.encode(pk_bytes.as_bytes()),
        private: URL_SAFE.encode(pkcs8_der.as_bytes()),
        secret: URL_SAFE.encode(secret),
        extra: HashMap::new(),
    })
}

fn build_checkin_payload(android_id: Option<i64>, security_token: Option<u64>) -> Vec<u8> {
    let req = AndroidCheckinRequest {
        id: android_id,
        checkin: Some(AndroidCheckinProto {
            r#type: Some(DEVICE_CHROME_BROWSER),
            chrome_build: Some(ChromeBuildProto {
                platform: Some(PLATFORM_LINUX),
                chrome_version: Some(CHROME_VERSION.to_string()),
                channel: Some(CHANNEL_STABLE),
            }),
        }),
        security_token,
        version: Some(3),
        user_serial_number: Some(0),
    };
    req.encode_to_vec()
}

async fn gcm_check_in(
    client: &reqwest::Client,
    android_id: Option<i64>,
    security_token: Option<u64>,
) -> std::result::Result<(u64, u64), CheckinFailure> {
    gcm_check_in_at(client, GCM_CHECKIN_URL, android_id, security_token).await
}

async fn gcm_check_in_at(
    client: &reqwest::Client,
    checkin_url: &str,
    android_id: Option<i64>,
    security_token: Option<u64>,
) -> std::result::Result<(u64, u64), CheckinFailure> {
    let payload = build_checkin_payload(android_id, security_token);
    let mut last_err = anyhow!("GCM checkin did not execute");

    for attempt in 1..=3 {
        match client
            .post(checkin_url)
            .header(CONTENT_TYPE, "application/x-protobuf")
            .body(payload.clone())
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| CheckinFailure::Transient(e.into()))?;
                let decoded = AndroidCheckinResponse::decode(bytes)
                    .context("failed to decode AndroidCheckinResponse protobuf")
                    .map_err(CheckinFailure::Transient)?;
                if let Some(ms) = decoded.time_msec {
                    record_server_unix_ms(ms);
                }
                let aid = decoded.android_id.ok_or_else(|| {
                    CheckinFailure::Transient(anyhow!("checkin response missing android_id"))
                })?;
                let st = decoded.security_token.ok_or_else(|| {
                    CheckinFailure::Transient(anyhow!("checkin response missing security_token"))
                })?;
                return Ok((aid, st));
            }
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                let err = anyhow!("GCM checkin HTTP {status}: {text}");
                // Only treat explicit credential rejection (401/403) as permanent.
                if android_id.is_some() && matches!(status.as_u16(), 401 | 403) {
                    return Err(CheckinFailure::Rejected(err));
                }
                last_err = err;
            }
            Err(e) => {
                last_err = e.into();
            }
        }
        tracing::warn!("GCM checkin attempt {attempt}/3 failed");
        if attempt < 3 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    Err(CheckinFailure::Transient(last_err))
}

async fn gcm_register(
    client: &reqwest::Client,
    android_id: u64,
    security_token: u64,
) -> Result<FcmGcmCredentials> {
    let gcm_app_id = format!("wp:{ANDROID_PACKAGE}#{}", Uuid::new_v4());
    let aid_str = android_id.to_string();
    let st_str = security_token.to_string();

    let form = [
        ("app", "org.chromium.linux"),
        ("X-subtype", gcm_app_id.as_str()),
        ("device", aid_str.as_str()),
        ("sender", GCM_SERVER_KEY_B64),
    ];

    let mut last_err = anyhow!("GCM register did not execute");
    for attempt in 1..=4 {
        match client
            .post(GCM_REGISTER_URL)
            .header("Authorization", format!("AidLogin {aid_str}:{st_str}"))
            .form(&form)
            .send()
            .await
        {
            Ok(resp) => {
                let text = resp.text().await.unwrap_or_default();
                if text.contains("Error") {
                    last_err = anyhow!("GCM register returned: {text}");
                } else if let Some((_, token)) = text.split_once('=') {
                    return Ok(FcmGcmCredentials {
                        token: token.trim().to_string(),
                        app_id: gcm_app_id,
                        android_id: aid_str,
                        security_token: st_str,
                        extra: HashMap::new(),
                    });
                } else {
                    last_err = anyhow!("unexpected GCM register body: {text}");
                }
            }
            Err(e) => {
                last_err = e.into();
            }
        }
        tracing::warn!("GCM register attempt {attempt}/4 failed");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    Err(last_err)
}

async fn fcm_install(client: &reqwest::Client) -> Result<FcmInstallation> {
    let mut fid = [0u8; 17];
    rand::fill(&mut fid);
    // Replace top 4 bits with FID header 0b0111
    fid[0] = 0b0111_0000 | (fid[0] & 0b0000_1111);
    let fid64 = STANDARD.encode(fid);

    let hb_header = STANDARD.encode(r#"{"heartbeats":[],"version":2}"#);
    let url = format!("{FCM_INSTALLATION_BASE}projects/{FIREBASE_PROJECT_ID}/installations");
    let body = json!({
        "appId": FIREBASE_APP_ID,
        "authVersion": AUTH_VERSION,
        "fid": fid64,
        "sdkVersion": SDK_VERSION,
    });

    let resp = client
        .post(&url)
        .header("x-firebase-client", hb_header)
        .header("x-goog-api-key", FIREBASE_API_KEY)
        .json(&body)
        .send()
        .await
        .context("FCM installation request failed")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(anyhow!("FCM installation HTTP {status}: {text}"));
    }

    let data: Value = resp.json().await?;
    let auth_token = data
        .pointer("/authToken/token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("FCM installation missing authToken.token"))?
        .to_string();
    let expires_in = data
        .pointer("/authToken/expiresIn")
        .and_then(Value::as_str)
        .and_then(|s| s.trim_end_matches('s').parse::<i64>().ok())
        .unwrap_or(604_800);
    let refresh_token = data
        .get("refreshToken")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let returned_fid = data
        .get("fid")
        .and_then(Value::as_str)
        .unwrap_or(&fid64)
        .to_string();
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();

    Ok(FcmInstallation {
        token: auth_token,
        expires_in,
        refresh_token,
        fid: returned_fid,
        created_at,
        extra: HashMap::new(),
    })
}

async fn fcm_register(
    client: &reqwest::Client,
    gcm: &FcmGcmCredentials,
    installation: &FcmInstallation,
    keys: &FcmKeys,
) -> Result<FcmRegistration> {
    let url = format!("{FCM_REGISTRATION_BASE}projects/{FIREBASE_PROJECT_ID}/registrations");
    let body = json!({
        "web": {
            "applicationPubKey": Value::Null,
            "auth": keys.secret,
            "endpoint": format!("{FCM_SEND_URL}{}", gcm.token),
            "p256dh": keys.public,
        }
    });

    let mut last_err = anyhow!("FCM register did not execute");
    for attempt in 1..=2 {
        match client
            .post(&url)
            .header("x-goog-api-key", FIREBASE_API_KEY)
            .header("x-goog-firebase-installations-auth", &installation.token)
            .json(&body)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let reg: FcmRegistration = resp
                    .json()
                    .await
                    .context("failed to parse FCM registration response")?;
                return Ok(reg);
            }
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                last_err = anyhow!("FCM registration HTTP {status}: {text}");
            }
            Err(e) => {
                last_err = e.into();
            }
        }
        tracing::warn!("FCM register attempt {attempt}/2 failed");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn checkin_distinguishes_transient_503_from_permanent_401() {
        let client = build_gcm_http_client().unwrap();

        // 401 -> permanent Rejected (fails immediately without 3 retries).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url_401 = format!("http://{}/checkin", listener.local_addr().unwrap());
        let srv_401 = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            sock.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndeny",
            )
            .await
            .unwrap();
        });
        let res = gcm_check_in_at(&client, &url_401, Some(123), Some(456)).await;
        assert!(matches!(res, Err(CheckinFailure::Rejected(_))));
        srv_401.await.unwrap();

        // 503 -> Transient (must NOT wipe stored FCM credentials).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url_503 = format!("http://{}/checkin", listener.local_addr().unwrap());
        let srv_503 = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                sock.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
                )
                .await
                .unwrap();
            }
        });
        let res = gcm_check_in_at(&client, &url_503, Some(123), Some(456)).await;
        assert!(matches!(res, Err(CheckinFailure::Transient(_))));
        srv_503.await.unwrap();
    }
}
