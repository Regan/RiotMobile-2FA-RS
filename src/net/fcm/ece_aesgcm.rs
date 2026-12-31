//! Pure-Rust Web Push `aesgcm` (draft-ietf-httpbis-encryption-encoding-03 /
//! draft-ietf-webpush-encryption-04) decryption with built-in multi-parameter
//! header parsing and padding-tolerant base64url decoding.

use aes_gcm::aead::Aead;
use aes_gcm::{Aes128Gcm, KeyInit, Nonce};
use base64::Engine;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::pkcs8::DecodePrivateKey;
use p256::{PublicKey, SecretKey};
use sha2::Sha256;
use thiserror::Error;
use zeroize::Zeroizing;

const DEFAULT_RECORD_SIZE: usize = 4096;
const TAG_LEN: usize = 16;

#[derive(Debug, Error)]
pub enum EceError {
    #[error("missing header parameter `{0}`")]
    MissingHeaderParam(&'static str),
    #[error("invalid base64url encoding in `{0}`")]
    InvalidBase64(&'static str),
    #[error("invalid receiver PKCS#8 private key: {0}")]
    InvalidPrivateKey(String),
    #[error("invalid sender EC public key (len={len}, first={first})")]
    InvalidSenderKey { len: usize, first: String },
    #[error("invalid salt length: expected 16, got {0}")]
    InvalidSaltLength(usize),
    #[error("HKDF key derivation failed")]
    HkdfFailed,
    #[error("AES-128-GCM decryption failed")]
    DecryptFailed,
    #[error("invalid record padding")]
    InvalidPadding,
    #[error("empty ciphertext")]
    EmptyPayload,
}

/// Extracts a named parameter from a Web Push header such as `crypto-key` or `encryption`.
/// Handles `;` and `,` delimiters, arbitrary order, whitespace, and optional quotes.
pub fn extract_header_param(header: &str, param_name: &str) -> Option<String> {
    for part in header.split([';', ',']) {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim().eq_ignore_ascii_case(param_name)
        {
            let cleaned = v.trim().trim_matches('"').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

/// Padding-tolerant URL-safe Base64 decoder.
pub fn decode_b64url(input: &str, field: &'static str) -> Result<Vec<u8>, EceError> {
    let trimmed = input.trim().trim_end_matches('=');
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(input.trim()))
        .map_err(|_| EceError::InvalidBase64(field))
}

/// Decrypts an incoming Google MCS Web Push payload encrypted with `aesgcm`.
pub fn decrypt_aesgcm(
    private_pkcs8_b64: &str,
    auth_secret_b64: &str,
    crypto_key_header: &str,
    encryption_header: &str,
    ciphertext: &[u8],
) -> Result<Vec<u8>, EceError> {
    if ciphertext.is_empty() {
        return Err(EceError::EmptyPayload);
    }

    let dh_str =
        extract_header_param(crypto_key_header, "dh").ok_or(EceError::MissingHeaderParam("dh"))?;
    let salt_str = extract_header_param(encryption_header, "salt")
        .ok_or(EceError::MissingHeaderParam("salt"))?;
    let record_size = extract_header_param(encryption_header, "rs")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n >= 3)
        .unwrap_or(DEFAULT_RECORD_SIZE);

    let sender_pub_bytes = decode_b64url(&dh_str, "dh")?;
    let salt = decode_b64url(&salt_str, "salt")?;
    if salt.len() != 16 {
        return Err(EceError::InvalidSaltLength(salt.len()));
    }

    let der_bytes = Zeroizing::new(decode_b64url(private_pkcs8_b64, "private")?);
    let auth_secret = Zeroizing::new(decode_b64url(auth_secret_b64, "secret")?);

    let receiver_sk = SecretKey::from_pkcs8_der(&der_bytes)
        .map_err(|e| EceError::InvalidPrivateKey(e.to_string()))?;
    let sender_pk = PublicKey::from_sec1_bytes(&sender_pub_bytes).map_err(|_| {
        let first = sender_pub_bytes
            .first()
            .map(|b| format!("0x{b:02x}"))
            .unwrap_or_else(|| "-".to_string());
        EceError::InvalidSenderKey {
            len: sender_pub_bytes.len(),
            first,
        }
    })?;

    let receiver_pub_point = receiver_sk.public_key().to_encoded_point(false);
    let receiver_pub_bytes = receiver_pub_point.as_bytes();
    let sender_pub_point = sender_pk.to_encoded_point(false);
    let sender_pub_norm = sender_pub_point.as_bytes();

    let (cek, base_nonce) = derive_aesgcm_keys(
        &receiver_sk,
        &sender_pk,
        receiver_pub_bytes,
        sender_pub_norm,
        &auth_secret,
        &salt,
    )?;

    let cipher = Aes128Gcm::new_from_slice(&cek[..]).map_err(|_| EceError::HkdfFailed)?;
    let chunk_size = record_size + TAG_LEN;
    let mut plaintext = Vec::new();

    for (seq, chunk) in ciphertext.chunks(chunk_size).enumerate() {
        if chunk.len() <= TAG_LEN + 2 {
            return Err(EceError::DecryptFailed);
        }
        let nonce_bytes = xor_nonce(&base_nonce, seq as u64);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let decrypted = cipher
            .decrypt(nonce, chunk)
            .map_err(|_| EceError::DecryptFailed)?;

        if decrypted.len() < 2 {
            return Err(EceError::InvalidPadding);
        }
        let pad_len = u16::from_be_bytes([decrypted[0], decrypted[1]]) as usize;
        if 2 + pad_len > decrypted.len() {
            return Err(EceError::InvalidPadding);
        }
        if decrypted[2..2 + pad_len].iter().any(|&b| b != 0) {
            return Err(EceError::InvalidPadding);
        }
        plaintext.extend_from_slice(&decrypted[2 + pad_len..]);
    }

    Ok(plaintext)
}

fn build_context(receiver_pub: &[u8], sender_pub: &[u8]) -> Vec<u8> {
    let mut ctx = Vec::with_capacity(6 + 2 + receiver_pub.len() + 2 + sender_pub.len());
    ctx.extend_from_slice(b"P-256\0");
    ctx.extend_from_slice(&(receiver_pub.len() as u16).to_be_bytes());
    ctx.extend_from_slice(receiver_pub);
    ctx.extend_from_slice(&(sender_pub.len() as u16).to_be_bytes());
    ctx.extend_from_slice(sender_pub);
    ctx
}

type ContentKeyAndNonce = (Zeroizing<[u8; 16]>, Zeroizing<[u8; 12]>);

fn derive_aesgcm_keys(
    local_sk: &SecretKey,
    remote_pk: &PublicKey,
    receiver_pub: &[u8],
    sender_pub: &[u8],
    auth_secret: &[u8],
    salt: &[u8],
) -> Result<ContentKeyAndNonce, EceError> {
    let shared = diffie_hellman(local_sk.to_nonzero_scalar(), remote_pk.as_affine());

    let hkdf_auth = Hkdf::<Sha256>::new(Some(auth_secret), shared.raw_secret_bytes());
    let mut ikm = Zeroizing::new([0u8; 32]);
    hkdf_auth
        .expand(b"Content-Encoding: auth\0", &mut ikm[..])
        .map_err(|_| EceError::HkdfFailed)?;

    let context = build_context(receiver_pub, sender_pub);
    let mut cek_info = Vec::with_capacity(25 + context.len());
    cek_info.extend_from_slice(b"Content-Encoding: aesgcm\0");
    cek_info.extend_from_slice(&context);

    let mut nonce_info = Vec::with_capacity(24 + context.len());
    nonce_info.extend_from_slice(b"Content-Encoding: nonce\0");
    nonce_info.extend_from_slice(&context);

    let hkdf_key = Hkdf::<Sha256>::new(Some(salt), &ikm[..]);
    let mut cek = Zeroizing::new([0u8; 16]);
    let mut base_nonce = Zeroizing::new([0u8; 12]);
    hkdf_key
        .expand(&cek_info, &mut cek[..])
        .map_err(|_| EceError::HkdfFailed)?;
    hkdf_key
        .expand(&nonce_info, &mut base_nonce[..])
        .map_err(|_| EceError::HkdfFailed)?;

    Ok((cek, base_nonce))
}

fn xor_nonce(base: &[u8; 12], seq: u64) -> [u8; 12] {
    let mut out = *base;
    let seq_bytes = seq.to_be_bytes();
    for i in 0..8 {
        out[4 + i] ^= seq_bytes[i];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::pkcs8::EncodePrivateKey;
    use rand::RngCore;

    fn encrypt_aesgcm_for_test(
        sender_sk: &SecretKey,
        receiver_pk: &PublicKey,
        auth_secret: &[u8],
        salt: &[u8; 16],
        plaintext: &[u8],
    ) -> Vec<u8> {
        let receiver_pub = receiver_pk.to_encoded_point(false);
        let sender_pub = sender_sk.public_key().to_encoded_point(false);
        let (cek, base_nonce) = derive_aesgcm_keys(
            sender_sk,
            receiver_pk,
            receiver_pub.as_bytes(),
            sender_pub.as_bytes(),
            auth_secret,
            salt,
        )
        .unwrap();
        let cipher = Aes128Gcm::new_from_slice(&cek[..]).unwrap();
        let mut record = Vec::with_capacity(2 + plaintext.len());
        record.extend_from_slice(&0u16.to_be_bytes());
        record.extend_from_slice(plaintext);
        let nonce = Nonce::from_slice(&base_nonce[..]);
        cipher.encrypt(nonce, record.as_ref()).unwrap()
    }

    #[test]
    fn aesgcm_roundtrip_and_multi_param_headers() {
        let mut rng = rand::thread_rng();
        let receiver_sk = SecretKey::random(&mut rng);
        let sender_sk = SecretKey::random(&mut rng);
        let mut auth_secret = [0u8; 16];
        let mut salt = [0u8; 16];
        rng.fill_bytes(&mut auth_secret);
        rng.fill_bytes(&mut salt);

        let payload = br#"{"suuid":"abc-123","cluster":"na","puuid":"p-1"}"#;
        let raw = encrypt_aesgcm_for_test(
            &sender_sk,
            &receiver_sk.public_key(),
            &auth_secret,
            &salt,
            payload,
        );

        let priv_b64 = URL_SAFE_NO_PAD.encode(receiver_sk.to_pkcs8_der().unwrap().as_bytes());
        let auth_b64 = URL_SAFE_NO_PAD.encode(auth_secret);
        let dh_b64 =
            URL_SAFE_NO_PAD.encode(sender_sk.public_key().to_encoded_point(false).as_bytes());
        let salt_b64 = URL_SAFE_NO_PAD.encode(salt);

        // Test all real-world header variations (including issue #14 multi-param headers)
        let header_variants = [
            (format!("dh={dh_b64}"), format!("salt={salt_b64}")),
            (
                format!("dh={dh_b64};p256ecdsa=AAAA"),
                format!("salt={salt_b64};rs=4096"),
            ),
            (
                format!("p256ecdsa=AAAA, dh=\"{dh_b64}\""),
                format!("rs=4096, salt=\"{salt_b64}\""),
            ),
        ];

        for (ck, enc) in header_variants {
            let decrypted = decrypt_aesgcm(&priv_b64, &auth_b64, &ck, &enc, &raw).unwrap();
            assert_eq!(decrypted, payload);
        }
    }

    #[test]
    fn rejects_invalid_ec_key_gracefully() {
        let mut rng = rand::thread_rng();
        let receiver_sk = SecretKey::random(&mut rng);
        let priv_b64 = URL_SAFE_NO_PAD.encode(receiver_sk.to_pkcs8_der().unwrap().as_bytes());
        let auth_b64 = URL_SAFE_NO_PAD.encode([1u8; 16]);
        let salt_b64 = URL_SAFE_NO_PAD.encode([2u8; 16]);
        let bad_dh = URL_SAFE_NO_PAD.encode([0u8; 12]);

        let err = decrypt_aesgcm(
            &priv_b64,
            &auth_b64,
            &format!("dh={bad_dh}"),
            &format!("salt={salt_b64}"),
            &[0u8; 32],
        )
        .unwrap_err();
        assert!(matches!(err, EceError::InvalidSenderKey { len: 12, .. }));
    }
}
