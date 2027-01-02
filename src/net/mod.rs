use std::sync::Once;

pub mod fcm;
pub mod login_cdp;
pub mod riot_api;
pub mod updater;

/// Installs the pure-Rust `ring` CryptoProvider as the process-wide `rustls` default once.
/// Required by `reqwest` (`rustls-no-provider`) before building HTTPS clients.
#[allow(deprecated)]
pub fn ensure_tls_provider() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}
