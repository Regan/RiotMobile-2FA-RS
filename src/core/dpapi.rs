use std::ptr;

use thiserror::Error;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::Zeroizing;

/// Versioned file envelope prefix (`R2FA` + format version `1`).
pub const VAULT_MAGIC: &[u8; 5] = b"R2FA\x01";

/// Application-scoped optional DPAPI entropy bound to RiotMobile-2FA-RS.
const VAULT_ENTROPY: &[u8] = b"RiotMobile-2FA-RS-Vault-v1";

#[derive(Debug, Error)]
pub enum DpapiError {
    #[error("vault file is corrupted or has an unrecognized header")]
    InvalidHeader,
    #[error("Windows DPAPI CryptProtectData failed: {0}")]
    ProtectFailed(String),
    #[error("Windows DPAPI CryptUnprotectData failed: {0}")]
    UnprotectFailed(String),
}

struct LocalFreeGuard(*mut u8);

impl Drop for LocalFreeGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.cast())));
            }
        }
    }
}

/// Encrypts `plaintext` with Windows DPAPI tied to the current Windows user account
/// and wraps it in the versioned `R2FA\x01` envelope.
pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, DpapiError> {
    protect_with_entropy(plaintext, VAULT_ENTROPY)
}

/// Decrypts a versioned `R2FA\x01` DPAPI envelope into a `Zeroizing<Vec<u8>>`.
pub fn unprotect(envelope: &[u8]) -> Result<Zeroizing<Vec<u8>>, DpapiError> {
    unprotect_with_entropy(envelope, VAULT_ENTROPY)
}

fn protect_with_entropy(plaintext: &[u8], entropy_bytes: &[u8]) -> Result<Vec<u8>, DpapiError> {
    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plaintext.len())
            .map_err(|_| DpapiError::ProtectFailed("payload too large".into()))?,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let mut entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_bytes.len() as u32,
        pbData: entropy_bytes.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptProtectData(
            &mut in_blob,
            windows::core::PCWSTR::null(),
            Some(&mut entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| DpapiError::ProtectFailed(e.to_string()))?;
    }

    let _guard = LocalFreeGuard(out_blob.pbData);
    let cipher = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };

    let mut result = Vec::with_capacity(VAULT_MAGIC.len() + cipher.len());
    result.extend_from_slice(VAULT_MAGIC);
    result.extend_from_slice(cipher);
    Ok(result)
}

fn unprotect_with_entropy(
    envelope: &[u8],
    entropy_bytes: &[u8],
) -> Result<Zeroizing<Vec<u8>>, DpapiError> {
    if envelope.len() <= VAULT_MAGIC.len() || &envelope[..VAULT_MAGIC.len()] != VAULT_MAGIC {
        return Err(DpapiError::InvalidHeader);
    }
    let cipher = &envelope[VAULT_MAGIC.len()..];

    let mut in_blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(cipher.len())
            .map_err(|_| DpapiError::UnprotectFailed("ciphertext too large".into()))?,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut entropy_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy_bytes.len() as u32,
        pbData: entropy_bytes.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    unsafe {
        CryptUnprotectData(
            &mut in_blob,
            Some(ptr::null_mut()),
            Some(&mut entropy_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| DpapiError::UnprotectFailed(e.to_string()))?;
    }

    let _guard = LocalFreeGuard(out_blob.pbData);
    let plain_slice =
        unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let plain = Zeroizing::new(plain_slice.to_vec());

    // Zeroize the Windows-allocated plaintext buffer before LocalFree releases it.
    unsafe {
        ptr::write_bytes(out_blob.pbData, 0, out_blob.cbData as usize);
    }

    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_and_tamper_rejection() {
        let secret = br#"[{"name":"Test#NA1","seed":"JBSWY3DPEHPK3PXP"}]"#;
        let encrypted = protect(secret).expect("DPAPI protect should succeed");
        assert!(encrypted.starts_with(VAULT_MAGIC));
        assert_ne!(&encrypted[VAULT_MAGIC.len()..], secret);

        let decrypted = unprotect(&encrypted).expect("DPAPI unprotect should succeed");
        assert_eq!(&decrypted[..], secret);

        // Tampered ciphertext must fail
        let mut tampered = encrypted.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert!(matches!(
            unprotect(&tampered),
            Err(DpapiError::UnprotectFailed(_))
        ));

        // Wrong header must fail with InvalidHeader
        assert!(matches!(
            unprotect(b"BAD!123456"),
            Err(DpapiError::InvalidHeader)
        ));

        // Wrong entropy must fail
        assert!(matches!(
            unprotect_with_entropy(&encrypted, b"wrong-entropy"),
            Err(DpapiError::UnprotectFailed(_))
        ));
    }
}
