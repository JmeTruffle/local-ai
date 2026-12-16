//! reqwest is built with `rustls-no-provider`, so a client cannot be built
//! until a rustls crypto provider is installed for the process. The provider
//! is `ring`, the same one the updater plugin installs.

/// Idempotent: a second call (or the plugin's own) leaves the first provider.
///
/// rustls 0.23.48 deprecated `ring::default_provider` because ring has no
/// post-quantum key exchange; the alternative (aws-lc-rs) needs CMake/NASM in
/// the Windows build. Classic TLS 1.2/1.3 to api.github.com is what the
/// updater plugin itself uses, so the deprecation is allowed here only.
#[allow(deprecated)]
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
