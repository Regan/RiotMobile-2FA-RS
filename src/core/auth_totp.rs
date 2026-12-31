use std::time::{SystemTime, UNIX_EPOCH};

use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use thiserror::Error;
use url::Url;
use zeroize::Zeroizing;

pub const PERIOD: u64 = 30;
pub const DIGITS: u32 = 6;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Error)]
pub enum TotpError {
    #[error("TOTP seed is empty")]
    EmptySeed,
    #[error("invalid Base32 TOTP seed: {0}")]
    InvalidBase32(String),
}

/// Normalizes a Base32 seed by stripping whitespace/hyphens/padding and uppercasing.
pub fn normalize_seed(seed: &str) -> String {
    seed.chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Decodes a Base32 seed (padded or unpadded, case-insensitive) into zeroizing key bytes.
pub fn decode_seed(seed_b32: &str) -> Result<Zeroizing<Vec<u8>>, TotpError> {
    let normalized = normalize_seed(seed_b32);
    if normalized.is_empty() {
        return Err(TotpError::EmptySeed);
    }
    let decoded = BASE32_NOPAD
        .decode(normalized.as_bytes())
        .map_err(|e| TotpError::InvalidBase32(e.to_string()))?;
    Ok(Zeroizing::new(decoded))
}

/// Generates a Riot Mobile HMAC-SHA256 TOTP code for a given Unix timestamp.
pub fn totp_sha256(seed_b32: &str, unix_secs: u64) -> Result<String, TotpError> {
    let key = decode_seed(seed_b32)?;
    let counter = unix_secs / PERIOD;
    let msg = counter.to_be_bytes();

    let mut mac =
        HmacSha256::new_from_slice(&key).map_err(|e| TotpError::InvalidBase32(e.to_string()))?;
    mac.update(&msg);
    let digest = mac.finalize().into_bytes();

    let offset = (digest[digest.len() - 1] & 0x0F) as usize;
    let code_int = (((digest[offset] & 0x7F) as u32) << 24)
        | ((digest[offset + 1] as u32) << 16)
        | ((digest[offset + 2] as u32) << 8)
        | (digest[offset + 3] as u32);
    let modulus = 10u32.pow(DIGITS);
    Ok(format!(
        "{:0width$}",
        code_int % modulus,
        width = DIGITS as usize
    ))
}

/// Generates the current 6-digit Riot Mobile SHA-256 TOTP code.
pub fn get_code(seed_b32: &str) -> Result<String, TotpError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    totp_sha256(seed_b32, now)
}

/// Formats a 6-digit code as `"123 456"` for readability.
pub fn format_code_spaced(code: &str) -> String {
    if code.len() == 6 {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_string()
    }
}

/// Returns `(current_step, remaining_fraction_0_to_1, remaining_seconds_ceil)`.
pub fn remaining_in_period() -> (u64, f32, u64) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let period_f = PERIOD as f64;
    let step = (now / period_f).floor() as u64;
    let elapsed = now % period_f;
    let remaining = (period_f - elapsed).clamp(0.0, period_f);
    let frac = (remaining / period_f) as f32;
    let sec = (remaining.ceil() as u64).clamp(1, PERIOD);
    (step, frac, sec)
}

/// Extracts a Base32 TOTP seed from a raw secret string or an `otpauth://` / `http(s)://` URL.
pub fn extract_seed(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if s.starts_with("http://") || s.starts_with("https://") || s.starts_with("otpauth://") {
        if let Ok(parsed) = Url::parse(s) {
            for (k, v) in parsed.query_pairs() {
                if (k == "seed" || k == "secret") && !v.is_empty() {
                    return Some(v.into_owned());
                }
            }
        }
        // Fallback query splitter matching reference auth_totp.py
        if let Some((_, query)) = s.split_once('?') {
            for kv in query.split('&') {
                if let Some(val) = kv
                    .strip_prefix("seed=")
                    .or_else(|| kv.strip_prefix("secret="))
                {
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
        return None;
    }
    Some(s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_sha256_vectors_match() {
        // RFC 6238 Appendix B SHA-256 test seed (32 ASCII bytes "12345678901234567890123456789012")
        let seed_bytes = b"12345678901234567890123456789012";
        let seed_b32 = BASE32_NOPAD.encode(seed_bytes);
        // RFC 6238 SHA-256 8-digit values modulo 10^6:
        // t=59 -> 46119246 -> 119246
        // t=1111111109 -> 68084774 -> 084774
        // t=1234567890 -> 91819424 -> 819424
        assert_eq!(totp_sha256(&seed_b32, 59).unwrap(), "119246");
        assert_eq!(totp_sha256(&seed_b32, 1_111_111_109).unwrap(), "084774");
        assert_eq!(totp_sha256(&seed_b32, 1_234_567_890).unwrap(), "819424");
    }

    #[test]
    fn base32_case_whitespace_and_padding_insensitive() {
        let a = totp_sha256("JBSWY3DPEHPK3PXP", 1_700_000_000).unwrap();
        let b = totp_sha256(" jbsw-y3dp ehpk3pxp==== ", 1_700_000_000).unwrap();
        assert_eq!(a, b);
        assert_eq!(format_code_spaced(&a).len(), 7);
    }

    #[test]
    fn extract_seed_handles_uris_and_raw() {
        assert_eq!(
            extract_seed("otpauth://totp/Riot:User?secret=JBSWY3DP&issuer=Riot").as_deref(),
            Some("JBSWY3DP")
        );
        assert_eq!(
            extract_seed("https://example.com/mfa?foo=1&seed=ABCD2345").as_deref(),
            Some("ABCD2345")
        );
        assert_eq!(extract_seed("  JBSWY3DP  ").as_deref(), Some("JBSWY3DP"));
        assert_eq!(extract_seed("https://example.com/no-query"), None);
        assert_eq!(extract_seed("   "), None);
    }
}
