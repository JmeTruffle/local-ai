//! The fine-grained GitHub token used to read releases. It lives only in Rust
//! memory and in Windows Credential Manager: no `Serialize`, redacted
//! `Debug`, never logged and never returned to the WebView.

use std::fmt;

use zeroize::Zeroizing;

use super::{UpdateError, UpdateErrorCode};

/// Prefix of GitHub fine-grained personal access tokens.
const PREFIX: &str = "github_pat_";
const MAX_LEN: usize = 255;

/// Wiped from memory when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(Zeroizing<String>);

impl Token {
    /// Accepts only the shape of a fine-grained token, so a pasted URL,
    /// password or classic token is refused before it is stored or sent.
    pub fn parse(raw: &str) -> Result<Self, UpdateError> {
        let value = raw.trim();
        let well_formed = value.len() <= MAX_LEN
            && value.strip_prefix(PREFIX).is_some_and(|rest| {
                rest.len() >= 20 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            });
        if well_formed {
            Ok(Self(Zeroizing::new(value.to_owned())))
        } else {
            Err(UpdateError::new(
                UpdateErrorCode::TokenInvalid,
                "Это не fine-grained токен GitHub (он начинается с github_pat_)",
            ))
        }
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// Where the token is kept between runs.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<Token>, UpdateError>;
    fn save(&self, token: &Token) -> Result<(), UpdateError>;
    /// Removing a token that is not there is not an error.
    fn clear(&self) -> Result<(), UpdateError>;
}

#[cfg(windows)]
fn store_error(action: &str) -> UpdateError {
    UpdateError::new(
        UpdateErrorCode::Internal,
        format!("Диспетчер учётных данных Windows: не удалось {action} токен"),
    )
}

/// Windows Credential Manager, generic credential
/// `com.jmetruffle.localai/github-updates` (the name `cmdkey /generic:` in
/// docs/RELEASES.md uses), persisted for this user on this computer only
/// (not roaming).
#[cfg(windows)]
pub struct CredentialManager {
    entry: keyring_core::Entry,
}

#[cfg(windows)]
impl CredentialManager {
    const SERVICE: &str = "com.jmetruffle.localai";
    const USER: &str = "github-updates";
    const TARGET: &str = "com.jmetruffle.localai/github-updates";

    pub fn open() -> Result<Self, UpdateError> {
        let store: std::sync::Arc<keyring_core::CredentialStore> =
            windows_native_keyring_store::Store::new()
                .map_err(|_| store_error("открыть хранилище для"))?;
        let modifiers =
            std::collections::HashMap::from([("persistence", "Local"), ("target", Self::TARGET)]);
        let entry = keyring_core::Entry::new_in_store_with_modifiers(
            &store,
            Self::SERVICE,
            Self::USER,
            &modifiers,
        )
        .map_err(|_| store_error("подготовить запись для"))?;
        Ok(Self { entry })
    }
}

#[cfg(windows)]
impl TokenStore for CredentialManager {
    fn load(&self) -> Result<Option<Token>, UpdateError> {
        match self.entry.get_password() {
            Ok(raw) => {
                let raw = Zeroizing::new(raw);
                // A damaged or foreign value is treated as "no token", not sent anywhere.
                Ok(Token::parse(&raw).ok())
            }
            // Not UTF-16 text (written by another tool): not a token of ours.
            Err(keyring_core::Error::NoEntry | keyring_core::Error::BadEncoding(_)) => Ok(None),
            Err(_) => Err(store_error("прочитать")),
        }
    }

    fn save(&self, token: &Token) -> Result<(), UpdateError> {
        self.entry
            .set_password(token.expose())
            .map_err(|_| store_error("сохранить"))
    }

    fn clear(&self) -> Result<(), UpdateError> {
        match self.entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(_) => Err(store_error("удалить")),
        }
    }
}

/// Outside Windows there is no supported secure store: the token is refused
/// rather than kept in a file.
#[cfg(not(windows))]
pub struct CredentialManager;

#[cfg(not(windows))]
impl CredentialManager {
    pub fn open() -> Result<Self, UpdateError> {
        Ok(Self)
    }
}

#[cfg(not(windows))]
impl TokenStore for CredentialManager {
    fn load(&self) -> Result<Option<Token>, UpdateError> {
        Ok(None)
    }

    fn save(&self, _token: &Token) -> Result<(), UpdateError> {
        Err(UpdateError::new(
            UpdateErrorCode::Internal,
            "Хранение токена поддерживается только в Windows",
        ))
    }

    fn clear(&self) -> Result<(), UpdateError> {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// In-memory store for service tests.
    #[derive(Default)]
    pub struct MemoryStore(pub std::sync::Mutex<Option<Token>>);

    impl TokenStore for MemoryStore {
        fn load(&self) -> Result<Option<Token>, UpdateError> {
            Ok(self.0.lock().expect("store").clone())
        }
        fn save(&self, token: &Token) -> Result<(), UpdateError> {
            *self.0.lock().expect("store") = Some(token.clone());
            Ok(())
        }
        fn clear(&self) -> Result<(), UpdateError> {
            *self.0.lock().expect("store") = None;
            Ok(())
        }
    }

    pub fn test_token() -> Token {
        Token::parse("github_pat_11AAAATESTONLY0000000000_notarealtoken").expect("token")
    }

    #[test]
    fn only_fine_grained_tokens_are_accepted() {
        assert!(Token::parse("  github_pat_11AAAATESTONLY0000000000_x  ").is_ok());
        for bad in [
            "",
            "ghp_classictoken000000000000000000000",
            "github_pat_short",
            "github_pat_11AAAA TESTONLY0000000000",
            "https://github.com/settings/tokens",
            &format!("github_pat_{}", "a".repeat(300)),
        ] {
            assert_eq!(
                Token::parse(bad).expect_err(bad).code,
                UpdateErrorCode::TokenInvalid,
                "{bad}"
            );
        }
    }

    #[test]
    fn debug_never_shows_the_value() {
        let shown = format!("{:?}", test_token());
        assert!(!shown.contains("github_pat"), "{shown}");
    }
}
