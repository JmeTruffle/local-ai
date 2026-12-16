//! Application updates from the private GitHub Releases of this repository
//! (ADR 0002). Network exchange with GitHub is ours (`http`, `github`); the
//! official updater plugin only compares versions, verifies the signature
//! and runs the NSIS installer.

pub mod gate;
pub mod github;
pub mod http;
pub mod install;
pub mod service;
pub mod signature;
pub mod token;

use serde::Serialize;

/// Owner and name of the only repository updates come from.
pub const REPOSITORY: &str = "JmeTruffle/local-ai";
/// Size limits from ADR 0002.
pub const RELEASE_MAX_BYTES: usize = 256 * 1024;
pub const MANIFEST_MAX_BYTES: usize = 64 * 1024;
pub const INSTALLER_MAX_BYTES: usize = 100 * 1024 * 1024;

/// Machine-readable reasons shown to the user; serialized for IPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UpdateErrorCode {
    Offline,
    TokenMissing,
    TokenInvalid,
    TokenForbidden,
    RateLimited,
    TooLarge,
    RedirectRejected,
    ReleaseInvalid,
    ManifestInvalid,
    AssetMismatch,
    TargetNotFound,
    SignatureInvalid,
    SignedVersionMismatch,
    InstallFailed,
    DownloadFailed,
    Cancelled,
    HttpError,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct UpdateError {
    pub code: UpdateErrorCode,
    pub message: String,
}

impl From<signature::SignatureError> for UpdateError {
    fn from(error: signature::SignatureError) -> Self {
        let code = match error {
            signature::SignatureError::Invalid(_) => UpdateErrorCode::SignatureInvalid,
            signature::SignatureError::VersionMismatch(_) => UpdateErrorCode::SignedVersionMismatch,
        };
        Self::new(code, error.to_string())
    }
}

impl UpdateError {
    pub fn new(code: UpdateErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
