//! Validation of the GitHub release and its `latest.json` (ADR 0002, section 1,
//! "Поиск обновления"). Every check fails closed; nothing here touches the
//! network, so all rules are unit-tested.

use serde::Deserialize;

use super::{INSTALLER_MAX_BYTES, REPOSITORY, UpdateError, UpdateErrorCode};

pub const MANIFEST_NAME: &str = "latest.json";
pub const TARGET: &str = "windows-x86_64";

/// A published release of this repository that passed all checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: semver::Version,
    pub notes: Option<String>,
    pub published_at: Option<String>,
    pub installer: Asset,
    pub manifest: Asset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub id: u64,
    pub size: u64,
    /// API URL `…/repos/<repo>/releases/assets/<id>`.
    pub api_url: String,
}

#[derive(Deserialize)]
struct ReleaseDto {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    published_at: Option<String>,
    body: Option<String>,
    assets: Vec<AssetDto>,
}

#[derive(Deserialize)]
struct AssetDto {
    id: u64,
    name: String,
    state: String,
    size: u64,
    url: String,
}

fn release_invalid(message: impl Into<String>) -> UpdateError {
    UpdateError::new(UpdateErrorCode::ReleaseInvalid, message)
}

fn manifest_invalid(message: impl Into<String>) -> UpdateError {
    UpdateError::new(UpdateErrorCode::ManifestInvalid, message)
}

/// Name the release workflow gives the NSIS installer of `version`
/// (GitHub replaces the space of "Local AI" with a dot).
pub fn installer_name(version: &semver::Version) -> String {
    format!("Local.AI_{version}_x64-setup.exe")
}

/// API URL of an asset of this repository, as GitHub reports it in `url`.
pub fn asset_api_url(api_base: &str, id: u64) -> String {
    format!("{api_base}/repos/{REPOSITORY}/releases/assets/{id}")
}

/// Parses `GET /repos/<repo>/releases/latest` and checks the release.
pub fn parse_release(body: &[u8], api_base: &str) -> Result<Release, UpdateError> {
    let dto: ReleaseDto = serde_json::from_slice(body)
        .map_err(|_| release_invalid("Ответ GitHub о релизе не распознан"))?;
    if dto.draft || dto.prerelease {
        return Err(release_invalid(
            "Последний релиз — черновик или предварительный",
        ));
    }
    let version = dto
        .tag_name
        .strip_prefix('v')
        .and_then(|v| semver::Version::parse(v).ok())
        .filter(|v| v.pre.is_empty() && v.build.is_empty())
        .ok_or_else(|| release_invalid(format!("Тег {:?} не вида vX.Y.Z", dto.tag_name)))?;

    let find = |name: &str| -> Result<Asset, UpdateError> {
        let mut matching = dto.assets.iter().filter(|a| a.name == name);
        let (Some(asset), None) = (matching.next(), matching.next()) else {
            return Err(release_invalid(format!(
                "В релизе должен быть ровно один файл {name}"
            )));
        };
        if asset.state != "uploaded" {
            return Err(release_invalid(format!(
                "Файл {name} загружен не полностью"
            )));
        }
        let expected = asset_api_url(api_base, asset.id);
        if asset.url != expected {
            return Err(UpdateError::new(
                UpdateErrorCode::AssetMismatch,
                format!("Файл {name} не принадлежит репозиторию {REPOSITORY}"),
            ));
        }
        Ok(Asset {
            id: asset.id,
            size: asset.size,
            api_url: expected,
        })
    };
    let installer = find(&installer_name(&version))?;
    let manifest = find(MANIFEST_NAME)?;
    if installer.size > INSTALLER_MAX_BYTES as u64 {
        return Err(UpdateError::new(
            UpdateErrorCode::TooLarge,
            "Установщик больше 100 МиБ",
        ));
    }
    Ok(Release {
        version,
        notes: dto.body,
        published_at: dto.published_at,
        installer,
        manifest,
    })
}

/// Checks `latest.json` against its release and returns it unchanged for
/// `Updater::restore_update`: the version must be the release's and the
/// installer URL must be exactly the installer asset of that release.
pub fn check_manifest(body: &[u8], release: &Release) -> Result<serde_json::Value, UpdateError> {
    let raw: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| manifest_invalid("latest.json не распознан"))?;
    let version = raw
        .get("version")
        .and_then(|v| v.as_str())
        .map(|v| v.trim_start_matches('v'))
        .and_then(|v| semver::Version::parse(v).ok())
        .ok_or_else(|| manifest_invalid("В latest.json нет версии"))?;
    if version != release.version {
        return Err(manifest_invalid(format!(
            "latest.json объявляет версию {version}, а релиз — {}",
            release.version
        )));
    }
    let platform = raw
        .get("platforms")
        .and_then(|p| p.get(TARGET))
        .ok_or_else(|| {
            UpdateError::new(
                UpdateErrorCode::TargetNotFound,
                format!("В latest.json нет сборки {TARGET}"),
            )
        })?;
    let url = platform.get("url").and_then(|u| u.as_str());
    if url != Some(release.installer.api_url.as_str()) {
        return Err(UpdateError::new(
            UpdateErrorCode::AssetMismatch,
            "Ссылка в latest.json ведёт не на установщик этого релиза",
        ));
    }
    let signed = platform
        .get("signature")
        .and_then(|s| s.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    if !signed {
        return Err(manifest_invalid("В latest.json нет подписи"));
    }
    Ok(raw)
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    pub const API: &str = "https://api.github.com";

    pub fn release_json(tag: &str, assets: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "tag_name": tag,
            "draft": false,
            "prerelease": false,
            "published_at": "2026-12-20T10:00:00Z",
            "body": "Исправления",
            "assets": assets,
        }))
        .expect("json")
    }

    pub fn asset(id: u64, name: &str, size: u64) -> serde_json::Value {
        json!({
            "id": id,
            "name": name,
            "state": "uploaded",
            "size": size,
            "url": asset_api_url(API, id),
            "browser_download_url": format!("https://github.com/{REPOSITORY}/releases/download/v0.2.2/{name}"),
        })
    }

    pub fn good_release() -> Vec<u8> {
        release_json(
            "v0.2.2",
            json!([
                asset(10, "Local.AI_0.2.2_x64-setup.exe", 3_000_000),
                asset(11, "Local.AI_0.2.2_x64-setup.exe.sig", 400),
                asset(12, "latest.json", 900),
            ]),
        )
    }

    pub fn manifest_json(version: &str, url: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": version,
            "notes": "Исправления",
            "pub_date": "2026-12-20T10:00:00Z",
            "platforms": { TARGET: { "signature": "c2ln", "url": url } },
        }))
        .expect("json")
    }

    fn code(result: Result<impl std::fmt::Debug, UpdateError>) -> UpdateErrorCode {
        result.expect_err("must fail").code
    }

    #[test]
    fn published_release_with_its_assets_is_accepted() {
        let release = parse_release(&good_release(), API).expect("valid");
        assert_eq!(release.version, semver::Version::new(0, 2, 2));
        assert_eq!(release.installer.id, 10);
        assert_eq!(release.manifest.id, 12);
        assert_eq!(release.installer.api_url, asset_api_url(API, 10));
    }

    #[test]
    fn drafts_prereleases_and_odd_tags_are_rejected() {
        let mut draft: serde_json::Value = serde_json::from_slice(&good_release()).expect("json");
        draft["draft"] = json!(true);
        let bytes = serde_json::to_vec(&draft).expect("json");
        assert_eq!(
            code(parse_release(&bytes, API)),
            UpdateErrorCode::ReleaseInvalid
        );
        draft["draft"] = json!(false);
        draft["prerelease"] = json!(true);
        let bytes = serde_json::to_vec(&draft).expect("json");
        assert_eq!(
            code(parse_release(&bytes, API)),
            UpdateErrorCode::ReleaseInvalid
        );
        for tag in ["0.2.2", "v0.2", "v0.2.2-beta.1", "latest", "v0.2.2+build"] {
            let bytes = release_json(tag, json!([]));
            assert_eq!(
                code(parse_release(&bytes, API)),
                UpdateErrorCode::ReleaseInvalid,
                "{tag}"
            );
        }
        assert_eq!(
            code(parse_release(b"<html>", API)),
            UpdateErrorCode::ReleaseInvalid
        );
    }

    #[test]
    fn assets_must_exist_once_be_uploaded_and_belong_to_this_repository() {
        let missing = release_json("v0.2.2", json!([asset(12, "latest.json", 900)]));
        assert_eq!(
            code(parse_release(&missing, API)),
            UpdateErrorCode::ReleaseInvalid
        );

        let twice = release_json(
            "v0.2.2",
            json!([
                asset(10, "Local.AI_0.2.2_x64-setup.exe", 1),
                asset(13, "Local.AI_0.2.2_x64-setup.exe", 1),
                asset(12, "latest.json", 900),
            ]),
        );
        assert_eq!(
            code(parse_release(&twice, API)),
            UpdateErrorCode::ReleaseInvalid
        );

        let mut partial = asset(10, "Local.AI_0.2.2_x64-setup.exe", 1);
        partial["state"] = json!("starter");
        let partial = release_json("v0.2.2", json!([partial, asset(12, "latest.json", 900)]));
        assert_eq!(
            code(parse_release(&partial, API)),
            UpdateErrorCode::ReleaseInvalid
        );

        let mut foreign = asset(10, "Local.AI_0.2.2_x64-setup.exe", 1);
        foreign["url"] = json!("https://api.github.com/repos/someone/else/releases/assets/10");
        let foreign = release_json("v0.2.2", json!([foreign, asset(12, "latest.json", 900)]));
        assert_eq!(
            code(parse_release(&foreign, API)),
            UpdateErrorCode::AssetMismatch
        );

        // An installer of another version in this release is not used.
        let other = release_json(
            "v0.2.2",
            json!([
                asset(10, "Local.AI_0.2.1_x64-setup.exe", 1),
                asset(12, "latest.json", 900),
            ]),
        );
        assert_eq!(
            code(parse_release(&other, API)),
            UpdateErrorCode::ReleaseInvalid
        );
    }

    #[test]
    fn oversized_installer_is_rejected_before_download() {
        let big = release_json(
            "v0.2.2",
            json!([
                asset(
                    10,
                    "Local.AI_0.2.2_x64-setup.exe",
                    INSTALLER_MAX_BYTES as u64 + 1
                ),
                asset(12, "latest.json", 900),
            ]),
        );
        assert_eq!(code(parse_release(&big, API)), UpdateErrorCode::TooLarge);
    }

    #[test]
    fn manifest_must_point_at_this_releases_installer() {
        let release = parse_release(&good_release(), API).expect("valid");
        let good = manifest_json("0.2.2", &asset_api_url(API, 10));
        let raw = check_manifest(&good, &release).expect("valid");
        assert_eq!(raw["version"], "0.2.2");

        let other_release = manifest_json("0.2.2", &asset_api_url(API, 99));
        assert_eq!(
            code(check_manifest(&other_release, &release)),
            UpdateErrorCode::AssetMismatch
        );
        let elsewhere = manifest_json("0.2.2", "https://example.com/Local.AI_0.2.2_x64-setup.exe");
        assert_eq!(
            code(check_manifest(&elsewhere, &release)),
            UpdateErrorCode::AssetMismatch
        );
        let wrong_version = manifest_json("0.2.3", &asset_api_url(API, 10));
        assert_eq!(
            code(check_manifest(&wrong_version, &release)),
            UpdateErrorCode::ManifestInvalid
        );
    }

    #[test]
    fn manifest_needs_target_and_signature() {
        let release = parse_release(&good_release(), API).expect("valid");
        let no_target = serde_json::to_vec(&json!({
            "version": "0.2.2",
            "platforms": { "linux-x86_64": { "signature": "c2ln", "url": "x" } },
        }))
        .expect("json");
        assert_eq!(
            code(check_manifest(&no_target, &release)),
            UpdateErrorCode::TargetNotFound
        );
        let unsigned = serde_json::to_vec(&json!({
            "version": "0.2.2",
            "platforms": { TARGET: { "signature": " ", "url": asset_api_url(API, 10) } },
        }))
        .expect("json");
        assert_eq!(
            code(check_manifest(&unsigned, &release)),
            UpdateErrorCode::ManifestInvalid
        );
    }
}
