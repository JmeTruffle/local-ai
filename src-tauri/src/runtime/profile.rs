//! Model profiles and the exact, allowlisted `llama-server` command line.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use serde::Serialize;

use super::install::Install;
use super::process::ProbeCommand;

/// Policy shared by the profiles (owner decisions 2026-12-15 and 2026-12-22):
/// all layers on GPU, one slot, MTP off, Flash Attention on, vision projector
/// on CPU, `--fit off`, prompt cache in RAM disabled. The KV cache type is
/// per profile: f16 for 8K, q8_0 for 16K (measured, docs/STAGE4_RESEARCH.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfile {
    pub id: String,
    pub name: String,
    pub ctx_size: u32,
    pub gpu_layers: u32,
    pub parallel: u32,
    pub cache_ram_mib: u32,
    pub port: u16,
    pub cache_type: CacheType,
}

/// KV cache data type, the same for K and V. Only measured values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheType {
    F16,
    Q8_0,
}

impl CacheType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "f16" => Some(Self::F16),
            "q8_0" => Some(Self::Q8_0),
            _ => None,
        }
    }
}

pub const HOST: &str = "127.0.0.1";

/// Every flag the launch line uses. Each must appear in `--help` of the
/// installed build before a start is attempted.
pub const REQUIRED_FLAGS: &[&str] = &[
    "--model",
    "--mmproj",
    "--no-mmproj-offload",
    "--host",
    "--port",
    "--ctx-size",
    "--gpu-layers",
    "--parallel",
    "--flash-attn",
    "--cache-type-k",
    "--cache-type-v",
    "--fit",
    "--cache-ram",
    "--temp",
    "--top-p",
    "--top-k",
    "--min-p",
    "--cors-origins",
    "--no-cors-credentials",
    "--no-webui",
    "--offline",
    "--metrics",
    "--log-colors",
    "--api-key",
];

/// Variables copied from the application environment. Everything else,
/// including `LLAMA_ARG_*`, `CUDA_*` and `GGML_*`, is not inherited.
#[cfg(windows)]
const INHERITED_ENV: &[&str] = &[
    "SystemRoot",
    "windir",
    "SystemDrive",
    "USERPROFILE",
    "LOCALAPPDATA",
    "APPDATA",
    "ProgramData",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
];
#[cfg(not(windows))]
const INHERITED_ENV: &[&str] = &["HOME", "LANG"];

/// Temporary-folder variables pointed at the application's own `tmp`
/// folder, so the server's temporary files stay inside the data folder.
#[cfg(windows)]
const TEMP_ENV: &[&str] = &["TEMP", "TMP"];
#[cfg(not(windows))]
const TEMP_ENV: &[&str] = &["TMPDIR"];
/// NVIDIA's documented variable for the CUDA JIT cache (by default in the
/// user profile, `%APPDATA%\NVIDIA\ComputeCache`).
const CUDA_CACHE_ENV: &str = "CUDA_CACHE_PATH";

/// Folders the managed server may write to, all inside the data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerDirs {
    /// Working directory.
    pub work: PathBuf,
    pub temp: PathBuf,
    pub gpu_cache: PathBuf,
}

pub const API_KEY_ENV: &str = "LLAMA_API_KEY";

/// Random per-launch API key. Lives only in Rust memory; never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl Drop for ApiKey {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

/// Fully specified launch: program, arguments, complete environment, cwd.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub command: ProbeCommand,
    pub port: u16,
    pub model: PathBuf,
}

/// Minimal environment for the install: inherited allowlist, temporary and
/// CUDA cache folders inside the data folder, and a `PATH` that starts with
/// the install's CUDA folder (as the official script does).
pub fn base_command(
    install: &Install,
    dirs: &ServerDirs,
    lookup: impl Fn(&str) -> Option<OsString>,
) -> ProbeCommand {
    let mut env: Vec<(OsString, OsString)> = INHERITED_ENV
        .iter()
        .filter_map(|name| lookup(name).map(|value| (OsString::from(name), value)))
        .collect();
    env.extend(
        TEMP_ENV
            .iter()
            .map(|name| (OsString::from(name), dirs.temp.clone().into_os_string())),
    );
    env.push((
        OsString::from(CUDA_CACHE_ENV),
        dirs.gpu_cache.clone().into_os_string(),
    ));
    let mut path = vec![install.cuda_dir.clone()];
    #[cfg(windows)]
    if let Some(system_root) = lookup("SystemRoot") {
        let root = PathBuf::from(system_root);
        path.push(root.join("System32"));
        path.push(root);
    }
    #[cfg(not(windows))]
    path.extend([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    if let Ok(joined) = std::env::join_paths(path) {
        env.push((OsString::from("PATH"), joined));
    }
    ProbeCommand {
        env,
        cwd: dirs.work.clone(),
    }
}

pub fn build_launch(
    install: &Install,
    profile: &ModelProfile,
    api_key: &ApiKey,
    base: ProbeCommand,
) -> LaunchSpec {
    let mut args: Vec<OsString> = Vec::with_capacity(48);
    let mut push = |flag: &str, value: Option<&OsStr>| {
        args.push(OsString::from(flag));
        if let Some(value) = value {
            args.push(value.to_os_string());
        }
    };
    let text = |value: String| OsString::from(value);
    push("--model", Some(install.model.as_os_str()));
    push("--mmproj", Some(install.mmproj.as_os_str()));
    push("--no-mmproj-offload", None);
    push("--host", Some(OsStr::new(HOST)));
    push("--port", Some(&text(profile.port.to_string())));
    push("--ctx-size", Some(&text(profile.ctx_size.to_string())));
    push("--gpu-layers", Some(&text(profile.gpu_layers.to_string())));
    push("--parallel", Some(&text(profile.parallel.to_string())));
    push("--flash-attn", Some(OsStr::new("on")));
    push(
        "--cache-type-k",
        Some(OsStr::new(profile.cache_type.as_str())),
    );
    push(
        "--cache-type-v",
        Some(OsStr::new(profile.cache_type.as_str())),
    );
    push("--fit", Some(OsStr::new("off")));
    push(
        "--cache-ram",
        Some(&text(profile.cache_ram_mib.to_string())),
    );
    // Server-side sampling defaults recommended by the official launcher.
    push("--temp", Some(OsStr::new("1.0")));
    push("--top-p", Some(OsStr::new("0.95")));
    push("--top-k", Some(OsStr::new("20")));
    push("--min-p", Some(OsStr::new("0")));
    push("--cors-origins", Some(OsStr::new("localhost")));
    push("--no-cors-credentials", None);
    push("--no-webui", None);
    push("--offline", None);
    push("--metrics", None);
    push("--log-colors", Some(OsStr::new("off")));

    let mut command = base;
    // The key goes through the environment, not the command line, so it is
    // not visible in process listings.
    command.env.push((
        OsString::from(API_KEY_ENV),
        OsString::from(api_key.expose()),
    ));
    LaunchSpec {
        program: install.exe.clone(),
        args,
        command,
        port: profile.port,
        model: install.model.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::capabilities::parse_help_flags;
    use crate::runtime::install;

    fn profile() -> ModelProfile {
        ModelProfile {
            id: "bonsai-8k".into(),
            name: "Bonsai 8K".into(),
            ctx_size: 8192,
            gpu_layers: 99,
            parallel: 1,
            cache_ram_mib: 0,
            port: 8080,
            cache_type: CacheType::F16,
        }
    }

    fn fixture_install() -> (tempfile::TempDir, Install) {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("Модели с пробелом");
        install::tests::fake_install(&root);
        let install = install::validate(&root).expect("valid");
        (dir, install)
    }

    fn test_dirs() -> ServerDirs {
        ServerDirs {
            work: PathBuf::from("data"),
            temp: PathBuf::from("data").join("tmp"),
            gpu_cache: PathBuf::from("data").join("cache").join("cuda"),
        }
    }

    fn hostile_env(name: &str) -> Option<OsString> {
        match name {
            "LLAMA_ARG_PORT" | "LLAMA_ARG_HOST" | "CUDA_VISIBLE_DEVICES" => Some("9".into()),
            _ if INHERITED_ENV.contains(&name) => Some(format!("value-of-{name}").into()),
            _ => None,
        }
    }

    fn args_text(spec: &LaunchSpec) -> Vec<String> {
        spec.args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn value_after(args: &[String], flag: &str) -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1).cloned())
    }

    #[test]
    fn launch_line_matches_owner_policy() {
        let (_dir, install) = fixture_install();
        let key = ApiKey::generate().expect("key");
        let spec = build_launch(
            &install,
            &profile(),
            &key,
            base_command(&install, &test_dirs(), hostile_env),
        );
        let args = args_text(&spec);
        assert_eq!(value_after(&args, "--host").as_deref(), Some("127.0.0.1"));
        assert_eq!(value_after(&args, "--port").as_deref(), Some("8080"));
        assert_eq!(value_after(&args, "--ctx-size").as_deref(), Some("8192"));
        assert_eq!(value_after(&args, "--gpu-layers").as_deref(), Some("99"));
        assert_eq!(value_after(&args, "--parallel").as_deref(), Some("1"));
        assert_eq!(value_after(&args, "--flash-attn").as_deref(), Some("on"));
        assert_eq!(value_after(&args, "--cache-type-k").as_deref(), Some("f16"));
        assert_eq!(value_after(&args, "--cache-type-v").as_deref(), Some("f16"));
        assert_eq!(value_after(&args, "--fit").as_deref(), Some("off"));
        assert_eq!(value_after(&args, "--cache-ram").as_deref(), Some("0"));
        assert!(args.contains(&"--no-mmproj-offload".to_owned()));
        // Paths with spaces and Cyrillic stay single arguments (no shell).
        assert_eq!(
            value_after(&args, "--model").as_deref(),
            Some(install.model.to_string_lossy().as_ref())
        );
        // MTP stays off: no speculative decoding flags at all.
        assert!(!args.iter().any(|a| a.starts_with("--spec")));
    }

    #[test]
    fn cache_type_of_the_profile_goes_to_k_and_v() {
        let (_dir, install) = fixture_install();
        let key = ApiKey::generate().expect("key");
        let mut q8 = profile();
        q8.cache_type = CacheType::Q8_0;
        let spec = build_launch(
            &install,
            &q8,
            &key,
            base_command(&install, &test_dirs(), hostile_env),
        );
        let args = args_text(&spec);
        assert_eq!(
            value_after(&args, "--cache-type-k").as_deref(),
            Some("q8_0")
        );
        assert_eq!(
            value_after(&args, "--cache-type-v").as_deref(),
            Some("q8_0")
        );
        let help = include_str!("../../tests/fixtures/llama-server-help-b12368.txt");
        assert!(help.contains("q8_0"), "b12368 accepts q8_0");
    }

    #[test]
    fn api_key_is_only_in_environment() {
        let (_dir, install) = fixture_install();
        let key = ApiKey::generate().expect("key");
        let spec = build_launch(
            &install,
            &profile(),
            &key,
            base_command(&install, &test_dirs(), hostile_env),
        );
        assert!(!args_text(&spec).iter().any(|a| a.contains(key.expose())));
        assert!(!args_text(&spec).contains(&"--api-key".to_owned()));
        let env_key = spec
            .command
            .env
            .iter()
            .find(|(k, _)| k == API_KEY_ENV)
            .map(|(_, v)| v.clone());
        assert_eq!(env_key, Some(OsString::from(key.expose())));
        assert!(
            !format!("{spec:?}").contains(key.expose()),
            "Debug must not leak the key"
        );
        assert_eq!(key.expose().len(), 64);
    }

    #[test]
    fn environment_is_allowlisted() {
        let (_dir, install) = fixture_install();
        let base = base_command(&install, &test_dirs(), hostile_env);
        let names: Vec<String> = base
            .env
            .iter()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with("LLAMA_ARG")
                    || (n.starts_with("CUDA_") && n != CUDA_CACHE_ENV))
        );
        for name in &names {
            assert!(
                name == "PATH"
                    || name == CUDA_CACHE_ENV
                    || TEMP_ENV.contains(&name.as_str())
                    || INHERITED_ENV.contains(&name.as_str()),
                "{name}"
            );
        }
        let value = |key: &str| {
            base.env
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| PathBuf::from(v))
        };
        // Temporary files and the CUDA cache stay in the data folder even
        // though the parent environment points elsewhere.
        for name in TEMP_ENV {
            assert_eq!(value(name), Some(test_dirs().temp), "{name}");
        }
        assert_eq!(value(CUDA_CACHE_ENV), Some(test_dirs().gpu_cache));
        assert_eq!(base.cwd, test_dirs().work);
        let path = base
            .env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.clone())
            .expect("PATH");
        let first = std::env::split_paths(&path).next().expect("first entry");
        assert_eq!(first, install.cuda_dir);
    }

    #[test]
    fn every_flag_used_is_in_the_required_list_and_in_the_installed_build() {
        let (_dir, install) = fixture_install();
        let key = ApiKey::generate().expect("key");
        let spec = build_launch(
            &install,
            &profile(),
            &key,
            base_command(&install, &test_dirs(), hostile_env),
        );
        let help = parse_help_flags(include_str!(
            "../../tests/fixtures/llama-server-help-b12368.txt"
        ));
        for arg in args_text(&spec).iter().filter(|a| a.starts_with("--")) {
            assert!(
                REQUIRED_FLAGS.contains(&arg.as_str()),
                "{arg} not in REQUIRED_FLAGS"
            );
            assert!(help.contains(arg), "{arg} not supported by b12368");
        }
    }

    #[test]
    fn keys_are_random() {
        let a = ApiKey::generate().expect("a");
        let b = ApiKey::generate().expect("b");
        assert_ne!(a, b);
    }
}
