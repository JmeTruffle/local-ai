//! Release checks of `release.yml` (docs/RELEASES.md, section 3), done with the
//! app's own updater code and the public key from `tauri.conf.json`:
//!
//! `verify-update <tauri.conf.json> <installer> <installer.sig> <version>`
//!   the signature is valid for the installer and the signed version;
//! `verify-update check-release <tauri.conf.json> <dir> <version> <api-base>`
//!   the draft in `<dir>/release.json` and `<dir>/latest.json` is accepted by
//!   the app's release parser once published, and the signature in latest.json
//!   verifies `<dir>/<installer>`.

#[path = "../../../src-tauri/src/updater/github.rs"]
mod github;
#[path = "../../../src-tauri/src/updater/signature.rs"]
mod signature;

use std::path::Path;
use std::process::ExitCode;

/// The app's constants and error type that `github.rs` uses (`src-tauri/src/updater/mod.rs`).
pub const REPOSITORY: &str = "JmeTruffle/local-ai";
pub const INSTALLER_MAX_BYTES: usize = 100 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateErrorCode {
    TooLarge,
    ReleaseInvalid,
    ManifestInvalid,
    AssetMismatch,
    TargetNotFound,
}

#[derive(Debug)]
pub struct UpdateError {
    pub code: UpdateErrorCode,
    pub message: String,
}

impl UpdateError {
    pub fn new(code: UpdateErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

fn update_error(error: UpdateError) -> String {
    format!("{:?}: {}", error.code, error.message)
}

/// The test key of the app's own tests must never reach a release.
const TEST_PUBKEY: &str = include_str!("../../../src-tauri/tests/fixtures/updater/test.key.pub");

fn production_pubkey(config: &str) -> Result<String, String> {
    let config: serde_json::Value = std::fs::read(config)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or("cannot read tauri.conf.json")?;
    let pubkey = config
        .pointer("/plugins/updater/pubkey")
        .and_then(|key| key.as_str())
        .filter(|key| !key.trim().is_empty())
        .ok_or("plugins.updater.pubkey is missing")?;
    if pubkey.trim() == TEST_PUBKEY.trim() {
        return Err("plugins.updater.pubkey is the test key; set the production public key".into());
    }
    Ok(pubkey.to_owned())
}

fn parse_version(version: &str) -> Result<semver::Version, String> {
    semver::Version::parse(version).map_err(|e| format!("version: {e}"))
}

fn verify_signature(args: &[String]) -> Result<String, String> {
    let [config, installer, sig, version] = args else {
        return Err(
            "usage: verify-update <tauri.conf.json> <installer> <installer.sig> <version>".into(),
        );
    };
    let pubkey = production_pubkey(config)?;
    let version = parse_version(version)?;
    let data = std::fs::read(installer).map_err(|e| format!("installer: {e}"))?;
    let signature = std::fs::read_to_string(sig).map_err(|e| format!("signature: {e}"))?;
    signature::verify(&pubkey, &signature, &data, &version).map_err(|e| e.to_string())?;
    Ok(format!(
        "signature valid for version {version} ({} bytes)",
        data.len()
    ))
}

fn check_release(args: &[String]) -> Result<String, String> {
    let [config, dir, version, api_base] = args else {
        return Err(
            "usage: verify-update check-release <tauri.conf.json> <dir> <version> <api-base>"
                .into(),
        );
    };
    let pubkey = production_pubkey(config)?;
    let version = parse_version(version)?;
    let dir = Path::new(dir);
    let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"));

    // The workflow only creates drafts; the app sees the release once the owner publishes it.
    let mut draft: serde_json::Value =
        serde_json::from_slice(&read("release.json")?).map_err(|_| "release.json is not JSON")?;
    if draft["draft"] != serde_json::Value::Bool(true) {
        return Err("release.json is not a draft".into());
    }
    let installer_name = github::installer_name(&version);
    let mut names: Vec<String> = draft["assets"]
        .as_array()
        .ok_or("release.json has no assets")?
        .iter()
        .filter_map(|asset| asset["name"].as_str().map(str::to_owned))
        .collect();
    names.sort_unstable();
    let sig_name = format!("{installer_name}.sig");
    let mut expected = vec![
        installer_name.clone(),
        sig_name,
        "SHA256SUMS".to_owned(),
        github::MANIFEST_NAME.to_owned(),
    ];
    expected.sort_unstable();
    if names != expected {
        return Err(format!(
            "release assets are {names:?}, expected {expected:?}"
        ));
    }
    draft["draft"] = serde_json::Value::Bool(false);
    let published = serde_json::to_vec(&draft).map_err(|e| e.to_string())?;

    let release = github::parse_release(&published, api_base).map_err(update_error)?;
    if release.version != version {
        return Err(format!(
            "release is {}, expected {version}",
            release.version
        ));
    }
    let manifest =
        github::check_manifest(&read(github::MANIFEST_NAME)?, &release).map_err(update_error)?;
    let installer = read(&installer_name)?;
    if installer.len() as u64 != release.installer.size {
        return Err("installer size differs from the release asset".into());
    }
    let signature = manifest
        .pointer(&format!("/platforms/{}/signature", github::TARGET))
        .and_then(|s| s.as_str())
        .ok_or("latest.json has no signature")?;
    signature::verify(&pubkey, signature, &installer, &version).map_err(|e| e.to_string())?;
    Ok(format!(
        "release v{version}: {} assets, latest.json points at installer asset {}, signature valid",
        names.len(),
        release.installer.id
    ))
}

fn run(args: &[String]) -> Result<String, String> {
    match args.split_first() {
        Some((command, rest)) if command == "check-release" => check_release(rest),
        _ => verify_signature(args),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("verify-update: {message}");
            ExitCode::FAILURE
        }
    }
}
