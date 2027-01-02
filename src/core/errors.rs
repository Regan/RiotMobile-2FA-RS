use std::fmt;

use thiserror::Error;

const MAX_BODY_CHARS: usize = 20_000;
const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "csrf-token",
    "x-csrf-token",
];

fn is_sensitive_header(name: &str) -> bool {
    SENSITIVE_HEADERS
        .iter()
        .any(|h| name.eq_ignore_ascii_case(h))
}

/// Rich API error carrying full HTTP context for the expandable error dialog.
#[derive(Debug, Clone, Error)]
#[error("{message}")]
pub struct ApiError {
    pub message: String,
    pub method: Option<String>,
    pub url: Option<String>,
    pub status: Option<u16>,
    pub reason: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl ApiError {
    pub fn simple(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            method: None,
            url: None,
            status: None,
            reason: None,
            headers: Vec::new(),
            body: None,
        }
    }

    pub fn from_response(
        message: impl Into<String>,
        method: &str,
        url: &str,
        status: reqwest::StatusCode,
        headers: &reqwest::header::HeaderMap,
        body_text: &str,
    ) -> Self {
        let hdrs = headers
            .iter()
            .map(|(k, v)| {
                let key = k.as_str().to_string();
                let val = if is_sensitive_header(&key) {
                    "[REDACTED]".to_string()
                } else {
                    v.to_str().unwrap_or("<binary>").to_string()
                };
                (key, val)
            })
            .collect();
        let formatted_body = format_body(body_text);
        Self {
            message: message.into(),
            method: Some(method.to_string()),
            url: Some(url.to_string()),
            status: Some(status.as_u16()),
            reason: status.canonical_reason().map(str::to_string),
            headers: hdrs,
            body: Some(formatted_body),
        }
    }

    pub fn describe(&self) -> String {
        let mut lines = vec![format!("ApiError: {}", self.message)];
        if let (Some(m), Some(u)) = (&self.method, &self.url) {
            lines.push(String::new());
            lines.push(format!("Request: {m} {u}"));
        }
        if let Some(code) = self.status {
            lines.push(String::new());
            let reason = self.reason.as_deref().unwrap_or("");
            lines.push(format!("Status: {code} {reason}").trim_end().to_string());
        }
        if !self.headers.is_empty() {
            lines.push("Response headers:".to_string());
            for (k, v) in &self.headers {
                lines.push(format!("  {k}: {v}"));
            }
        }
        if let Some(body) = &self.body {
            lines.push("Response body:".to_string());
            lines.push(body.clone());
        }
        lines.join("\n")
    }
}

fn format_body(text: &str) -> String {
    if text.is_empty() {
        return "(empty body)".to_string();
    }
    let formatted = serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| text.to_string());
    if formatted.chars().count() > MAX_BODY_CHARS {
        formatted.chars().take(MAX_BODY_CHARS).collect()
    } else {
        formatted
    }
}

/// Formats any `anyhow::Error` (including `ApiError`) into a detailed copy-pasteable dump.
pub fn describe_error(err: &anyhow::Error) -> String {
    if let Some(api_err) = err.downcast_ref::<ApiError>() {
        return api_err.describe();
    }
    let mut out = String::new();
    let _ = fmt::write(&mut out, format_args!("{err:?}"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;
    use reqwest::header::{HeaderMap, HeaderValue};

    #[test]
    fn api_error_redacts_sensitive_response_headers() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "set-cookie",
            HeaderValue::from_static("ssid=super-secret-cookie; HttpOnly"),
        );
        headers.insert(
            "authorization",
            HeaderValue::from_static("Bearer secret-jwt"),
        );
        headers.insert("content-type", HeaderValue::from_static("application/json"));

        let err = ApiError::from_response(
            "Request failed",
            "POST",
            "https://example.invalid/test",
            StatusCode::UNAUTHORIZED,
            &headers,
            r#"{"error":"unauthorized"}"#,
        );
        let dump = err.describe();
        assert!(!dump.contains("super-secret-cookie"));
        assert!(!dump.contains("secret-jwt"));
        assert!(dump.contains("set-cookie: [REDACTED]"));
        assert!(dump.contains("authorization: [REDACTED]"));
        assert!(dump.contains("content-type: application/json"));
    }
}
