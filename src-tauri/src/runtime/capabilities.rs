//! What the installed `llama-server` build supports, read from its own
//! `--version` and `--help` output instead of assumed.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use super::process::{self, CaptureError, ProbeCommand};

/// Upper bound for one probe; the real build answers in about a second.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// `--help` of build b12368 is ~45 KB; anything far larger is not a llama-server.
const PROBE_MAX_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildInfo {
    /// The `version:` line as printed by the build, e.g. `0.7.0-dev (build 12368, commit cefef7c9d)`.
    pub version: String,
    pub build: Option<u32>,
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    pub build: BuildInfo,
    pub flags: BTreeSet<String>,
}

impl Capabilities {
    pub fn missing<'a>(&self, required: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        required
            .into_iter()
            .filter(|flag| !self.flags.contains(*flag))
            .map(str::to_owned)
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("cannot run {what}: {source}")]
    Run {
        what: &'static str,
        source: CaptureError,
    },
    #[error("{what} printed no recognisable output")]
    Unrecognised { what: &'static str },
}

/// Parses the `version: ...` line. The build prints it to stderr, so callers
/// pass both streams.
pub fn parse_version(output: &str) -> Option<BuildInfo> {
    let line = output
        .lines()
        .find_map(|line| line.trim().strip_prefix("version:"))?
        .trim();
    if line.is_empty() {
        return None;
    }
    let build = line
        .split_once("(build ")
        .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok());
    let commit = line
        .split_once("commit ")
        .map(|(_, rest)| {
            rest.chars()
                .take_while(char::is_ascii_hexdigit)
                .collect::<String>()
        })
        .filter(|commit| !commit.is_empty());
    Some(BuildInfo {
        version: line.to_owned(),
        build,
        commit,
    })
}

/// Collects option names from `--help`. Option lines start at column 0 with
/// `-`; the names end where the description column begins (a run of two or
/// more spaces that does not follow a comma).
pub fn parse_help_flags(help: &str) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    for line in help.lines().filter(|line| line.starts_with('-')) {
        let mut names = String::new();
        for segment in line.split("  ").filter(|s| !s.trim().is_empty()) {
            names.push(' ');
            names.push_str(segment.trim());
            if !segment.trim_end().ends_with(',') {
                break;
            }
        }
        flags.extend(
            names
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|token| is_flag_name(token))
                .map(str::to_owned),
        );
    }
    flags
}

fn is_flag_name(token: &str) -> bool {
    let name = token.trim_start_matches('-');
    let dashes = token.len() - name.len();
    (1..=2).contains(&dashes)
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Runs `--version` and `--help` of `exe` in its own Job Object with the
/// minimal environment. Cancellation kills the probe and waits for it.
pub async fn probe(
    exe: &Path,
    base: &ProbeCommand,
    cancel: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<Capabilities, ProbeError> {
    let version_out = process::capture(
        exe,
        &["--version"],
        base,
        PROBE_TIMEOUT,
        PROBE_MAX_BYTES,
        cancel,
    )
    .await
    .map_err(|source| ProbeError::Run {
        what: "--version",
        source,
    })?;
    let build =
        parse_version(&version_out).ok_or(ProbeError::Unrecognised { what: "--version" })?;
    let help_out = process::capture(
        exe,
        &["--help"],
        base,
        PROBE_TIMEOUT,
        PROBE_MAX_BYTES,
        cancel,
    )
    .await
    .map_err(|source| ProbeError::Run {
        what: "--help",
        source,
    })?;
    let flags = parse_help_flags(&help_out);
    if flags.is_empty() {
        return Err(ProbeError::Unrecognised { what: "--help" });
    }
    Ok(Capabilities { build, flags })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = include_str!("../../tests/fixtures/llama-server-help-b12368.txt");
    const VERSION: &str = include_str!("../../tests/fixtures/llama-server-version-b12368.txt");

    #[test]
    fn parses_version_of_installed_build() {
        let info = parse_version(VERSION).expect("version");
        assert_eq!(info.version, "0.7.0-dev (build 12368, commit cefef7c9d)");
        assert_eq!(info.build, Some(12368));
        assert_eq!(info.commit.as_deref(), Some("cefef7c9d"));
    }

    #[test]
    fn version_without_marker_is_rejected() {
        assert_eq!(parse_version("usage: something else"), None);
        assert_eq!(parse_version("version:   "), None);
    }

    #[test]
    fn help_contains_every_flag_the_profiles_use() {
        let flags = parse_help_flags(HELP);
        for flag in super::super::profile::REQUIRED_FLAGS {
            assert!(flags.contains(*flag), "{flag} missing from parsed help");
        }
    }

    #[test]
    fn help_parser_reads_aliases_and_wrapped_option_lines() {
        let flags = parse_help_flags(HELP);
        for flag in [
            "-ngl",
            "--gpu-layers",
            "--n-gpu-layers",
            "-kvu",
            "--no-kv-unified",
            "-ngld",
            "--n-gpu-layers-draft",
            "--no-cors-credentials",
            "-fitc",
        ] {
            assert!(flags.contains(flag), "{flag} missing");
        }
        // Words from descriptions and section headers are not flags.
        assert!(!flags.contains("-----"));
        assert!(!flags.contains("-1"));
        assert!(!flags.contains("--option-that-does-not-exist"));
    }

    #[test]
    fn missing_reports_absent_flags_only() {
        let caps = Capabilities {
            build: parse_version(VERSION).expect("version"),
            flags: parse_help_flags("--port PORT    port\n--host HOST    host\n"),
        };
        assert_eq!(caps.missing(["--port", "--fit"]), vec!["--fit".to_owned()]);
    }
}
