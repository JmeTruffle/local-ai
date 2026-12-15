//! Used by the `verify` job of `release.yml` (docs/RELEASES.md, section 3):
//! checks a signed installer exactly as the app does, with the public key
//! from `tauri.conf.json` of the release commit.
//!
//! `verify-update <tauri.conf.json> <installer> <installer.sig> <version>`

#[path = "../../../src-tauri/src/updater/signature.rs"]
mod signature;

use std::process::ExitCode;

/// The test key of the app's own tests must never reach a release.
const TEST_PUBKEY: &str = include_str!("../../../src-tauri/tests/fixtures/updater/test.key.pub");

fn run(args: &[String]) -> Result<String, String> {
    let [config, installer, sig, version] = args else {
        return Err(
            "usage: verify-update <tauri.conf.json> <installer> <installer.sig> <version>".into(),
        );
    };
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
    let version = semver::Version::parse(version).map_err(|e| format!("version: {e}"))?;
    let data = std::fs::read(installer).map_err(|e| format!("installer: {e}"))?;
    let signature = std::fs::read_to_string(sig).map_err(|e| format!("signature: {e}"))?;
    signature::verify(pubkey, &signature, &data, &version).map_err(|e| e.to_string())?;
    Ok(format!(
        "signature valid for version {version} ({} bytes)",
        data.len()
    ))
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
