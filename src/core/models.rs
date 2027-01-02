use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroize;

use crate::core::auth_totp::normalize_seed;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Account {
    pub name: String,
    pub seed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso_expires: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Account {
    pub fn riot_id_key(&self) -> Option<&str> {
        self.puuid
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
    }

    pub fn new(name: impl Into<String>, seed: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            seed: seed.into(),
            puuid: None,
            sso: None,
            sso_expires: None,
            access_token: None,
            extra: HashMap::new(),
        }
    }

    pub fn normalized_seed(&self) -> String {
        normalize_seed(&self.seed)
    }

    pub fn has_sso(&self) -> bool {
        self.sso
            .as_ref()
            .and_then(|m| m.get("ssid"))
            .is_some_and(|v| !v.is_empty())
    }

    pub fn has_push_capability(&self) -> bool {
        self.riot_id_key().is_some() && self.has_sso()
    }

    pub fn has_qr_capability(&self) -> bool {
        self.has_sso()
    }

    pub fn is_sso_known_expired(&self) -> bool {
        if !self.has_sso() {
            return false;
        }
        let Some(exp) = self.sso_expires else {
            return false;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        exp > 0 && exp < now
    }

    pub fn is_generic_name(name: &str) -> bool {
        let trimmed = name.trim();
        trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("unknown")
            || trimmed.eq_ignore_ascii_case("imported account")
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        self.seed.zeroize();
        if let Some(token) = &mut self.access_token {
            token.zeroize();
        }
        if let Some(sso) = &mut self.sso {
            for val in sso.values_mut() {
                val.zeroize();
            }
        }
    }
}

/// Exact JSON schema compatible with Python `firebase-messaging` (`fcm_credentials.json`).
#[derive(Clone, Serialize, Deserialize)]
pub struct FcmCredentials {
    pub gcm: FcmGcmCredentials,
    pub keys: FcmKeys,
    pub fcm: FcmSection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<FcmStoredConfig>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl FcmCredentials {
    pub fn fcm_token(&self) -> &str {
        &self.fcm.registration.token
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FcmGcmCredentials {
    pub token: String,
    pub app_id: String,
    pub android_id: String,
    pub security_token: String,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Drop for FcmGcmCredentials {
    fn drop(&mut self) {
        self.token.zeroize();
        self.security_token.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FcmKeys {
    pub public: String,
    pub private: String,
    pub secret: String,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Drop for FcmKeys {
    fn drop(&mut self) {
        self.private.zeroize();
        self.secret.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FcmSection {
    pub registration: FcmRegistration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation: Option<FcmInstallation>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FcmRegistration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<Value>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Drop for FcmRegistration {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FcmInstallation {
    pub token: String,
    #[serde(default)]
    pub expires_in: i64,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub fid: String,
    #[serde(default)]
    pub created_at: f64,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Drop for FcmInstallation {
    fn drop(&mut self) {
        self.token.zeroize();
        self.refresh_token.zeroize();
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FcmStoredConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vapid_key: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub tray_hint_shown: bool,
    #[serde(default)]
    pub legacy_import_dismissed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_browser_path: Option<String>,
    #[serde(default = "default_true")]
    pub auto_clear_clipboard: bool,
    #[serde(default)]
    pub hide_from_capture: bool,
    #[serde(default = "default_true")]
    pub reverse_geocode_enabled: bool,
    /// Preserve newer settings when toggling one preference in an older build.
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            tray_hint_shown: false,
            legacy_import_dismissed: false,
            custom_browser_path: None,
            auto_clear_clipboard: true,
            hide_from_capture: false,
            reverse_geocode_enabled: true,
            extra: HashMap::new(),
        }
    }
}

#[derive(Clone)]
pub struct MfaPushPayload {
    pub suuid: Option<String>,
    pub cluster: Option<String>,
    pub puuid: Option<String>,
    pub riot_id_game_name: Option<String>,
    pub riot_id_tag_line: Option<String>,
    pub geolocation_latitude: Option<String>,
    pub geolocation_longitude: Option<String>,
    pub attempted_at: Option<i64>,
    pub raw: serde_json::Map<String, Value>,
}

impl MfaPushPayload {
    pub fn from_json_map(map: serde_json::Map<String, Value>) -> Self {
        let get_str = |k: &str| -> Option<String> {
            match map.get(k)? {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            }
        };
        let attempted_at = map.get("attempted_at").and_then(|v| match v {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => s.parse::<i64>().ok(),
            _ => None,
        });
        Self {
            suuid: get_str("suuid"),
            cluster: get_str("cluster"),
            puuid: get_str("puuid"),
            riot_id_game_name: get_str("riot_id_game_name"),
            riot_id_tag_line: get_str("riot_id_tag_line"),
            geolocation_latitude: get_str("geolocation_latitude"),
            geolocation_longitude: get_str("geolocation_longitude"),
            attempted_at,
            raw: map,
        }
    }

    pub fn display_riot_id(&self, fallback: &str) -> String {
        match (&self.riot_id_game_name, &self.riot_id_tag_line) {
            (Some(gn), Some(tl)) => format!("{gn}#{tl}"),
            (Some(gn), None) => gn.clone(),
            _ => fallback.to_string(),
        }
    }
}

#[derive(Clone, Default)]
pub struct QrGeoInfo {
    pub lat: Option<String>,
    pub lon: Option<String>,
    pub timestamp_ms: Option<i64>,
}

impl QrGeoInfo {
    /// Extracts `(lat, lon, timestamp_ms)` from a Riot QR session-info JSON response.
    pub fn from_session_info(info: &Value) -> Self {
        let Some(obj) = info.as_object() else {
            return Self::default();
        };
        for key in ["request", "auth_session"] {
            if let Some(node) = obj.get(key).and_then(|v| v.as_object())
                && let Some(geo) = node.get("geolocation").and_then(|v| v.as_object())
            {
                let lat = geo.get("lat").and_then(value_to_nonempty_string);
                let lon = geo.get("lon").and_then(value_to_nonempty_string);
                if lat.is_some() && lon.is_some() {
                    let timestamp_ms = node.get("timestamp").and_then(|v| match v {
                        Value::Number(n) => n.as_i64(),
                        Value::String(s) => s.parse::<i64>().ok(),
                        _ => None,
                    });
                    return Self {
                        lat,
                        lon,
                        timestamp_ms,
                    };
                }
            }
        }
        Self::default()
    }
}

fn value_to_nonempty_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

// Do not let nested or pretty Debug output expose a field added to a model later.
macro_rules! redacted_debug {
    ($($model:ty),+ $(,)?) => {
        $(
            impl std::fmt::Debug for $model {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str(concat!(stringify!($model), "([REDACTED])"))
                }
            }
        )+
    };
}

redacted_debug!(
    Account,
    AppSettings,
    FcmCredentials,
    FcmGcmCredentials,
    FcmKeys,
    FcmSection,
    FcmRegistration,
    FcmInstallation,
    FcmStoredConfig,
    MfaPushPayload,
    QrGeoInfo,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_debug_redacts_even_nested_and_unknown_fields() {
        let mut account = Account::new("private-name", "private-seed");
        account.sso = Some(HashMap::from([("cookie".into(), "private-cookie".into())]));
        account.access_token = Some("private-token".into());
        account
            .extra
            .insert("custom".into(), Value::from("private-extra"));
        assert_eq!(format!("{account:?}"), "Account([REDACTED])");
        assert!(!format!("{:#?}", [account]).contains("private-"));
    }

    #[test]
    fn settings_defaults_match_empty_json() {
        let parsed: AppSettings = serde_json::from_str("{}").unwrap();
        let def = AppSettings::default();
        assert!(parsed.auto_clear_clipboard && def.auto_clear_clipboard);
        assert!(parsed.reverse_geocode_enabled && def.reverse_geocode_enabled);
        assert!(!parsed.hide_from_capture && !def.hide_from_capture);
    }
}
