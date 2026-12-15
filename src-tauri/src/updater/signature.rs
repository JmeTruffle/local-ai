//! Minisign check of a downloaded installer, with the same rules as
//! `tauri-plugin-updater` (`verify_signature`, `requireSignedVersion`): the
//! signature must come from our public key and its trusted comment must name
//! exactly the announced version. The plugin checks again in `install`.
//! Kept separate so the release `verify` job and tests use the same code.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use minisign_verify::{PublicKey, Signature};
use semver::Version;

use super::{UpdateError, UpdateErrorCode};

fn invalid(message: &str) -> UpdateError {
    UpdateError::new(UpdateErrorCode::SignatureInvalid, message)
}

fn decode(base64: &str) -> Option<String> {
    let bytes = STANDARD.decode(base64.trim()).ok()?;
    String::from_utf8(bytes).ok()
}

/// `pubkey` and `signature` are base64 of the minisign text files, as in
/// `tauri.conf.json` and `latest.json`.
pub fn verify(
    pubkey: &str,
    signature: &str,
    data: &[u8],
    version: &Version,
) -> Result<(), UpdateError> {
    let public_key = decode(pubkey)
        .and_then(|text| PublicKey::decode(&text).ok())
        .ok_or_else(|| invalid("Открытый ключ обновлений в сборке повреждён"))?;
    let signature = decode(signature)
        .and_then(|text| Signature::decode(&text).ok())
        .ok_or_else(|| invalid("Подпись обновления повреждена"))?;
    // Legacy (non-prehashed) signatures are refused: the CLI signs prehashed.
    public_key
        .verify(data, &signature, false)
        .map_err(|_| invalid("Подпись не совпадает: пакет изменён или подписан другим ключом"))?;
    // The trusted comment is covered by the signature checked above.
    let signed = signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
        .and_then(|v| Version::parse(v).ok());
    match signed {
        Some(signed) if &signed == version => Ok(()),
        _ => Err(UpdateError::new(
            UpdateErrorCode::SignedVersionMismatch,
            format!("Пакет подписан не для версии {version}"),
        )),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Test-only key pair made with `tauri signer generate`; the private half
    /// was never committed. Signatures were made with `tauri signer sign
    /// --app-version 0.2.2` (Tauri CLI 2.13.1).
    pub const TEST_PUBKEY: &str = include_str!("../../tests/fixtures/updater/test.key.pub");
    pub const PAYLOAD: &[u8] = include_bytes!("../../tests/fixtures/updater/payload.bin");
    pub const SIGNATURE: &str = include_str!("../../tests/fixtures/updater/sig-0.2.2");
    const OTHER_KEY: &str = include_str!("../../tests/fixtures/updater/sig-other-key");
    const NO_VERSION: &str = include_str!("../../tests/fixtures/updater/sig-no-version");

    fn v(s: &str) -> Version {
        Version::parse(s).expect("version")
    }

    #[test]
    fn signature_from_our_key_for_this_version_is_accepted() {
        verify(TEST_PUBKEY, SIGNATURE, PAYLOAD, &v("0.2.2")).expect("valid");
    }

    #[test]
    fn changed_bytes_or_foreign_key_are_rejected() {
        let mut changed = PAYLOAD.to_vec();
        changed[0] ^= 1;
        let error = verify(TEST_PUBKEY, SIGNATURE, &changed, &v("0.2.2")).expect_err("changed");
        assert_eq!(error.code, UpdateErrorCode::SignatureInvalid);
        let error = verify(TEST_PUBKEY, OTHER_KEY, PAYLOAD, &v("0.2.2")).expect_err("other key");
        assert_eq!(error.code, UpdateErrorCode::SignatureInvalid);
        let error = verify(TEST_PUBKEY, "not base64!", PAYLOAD, &v("0.2.2")).expect_err("garbage");
        assert_eq!(error.code, UpdateErrorCode::SignatureInvalid);
    }

    #[test]
    fn signed_version_must_match_and_be_present() {
        let error =
            verify(TEST_PUBKEY, SIGNATURE, PAYLOAD, &v("0.2.3")).expect_err("other version");
        assert_eq!(error.code, UpdateErrorCode::SignedVersionMismatch);
        let error = verify(TEST_PUBKEY, NO_VERSION, PAYLOAD, &v("0.2.2")).expect_err("no version");
        assert_eq!(error.code, UpdateErrorCode::SignedVersionMismatch);
    }
}
