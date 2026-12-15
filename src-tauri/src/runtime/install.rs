//! Read-only validation of an existing Bonsai (PrismML llama.cpp) install.
//! Nothing here writes to the install directory.

use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;

const SERVER_EXE: &str = "llama-server.exe";
const SERVER_IMPL_DLL: &str = "llama-server-impl.dll";
const RELEASE_FILE: &str = ".llama_release";
/// Directory that `scripts\start_llama_server.ps1` uses for its defaults
/// (`BONSAI_FAMILY=bonsai25`, `BONSAI_MODEL=27B`): `models\bonsai25-gguf\27B`.
const MODEL_DIR: [&str; 3] = ["models", "bonsai25-gguf", "27B"];
/// The script's CUDA order, limited to the PTQ1_0 band: the profiles and the
/// memory checks of this app were made for PTQ1_0, so its PQ2_0 fallback is
/// deliberately not taken. Matched case-insensitively against the file name end.
const MODEL_SUFFIXES: [&str; 2] = ["-ptq1_0-mtp.gguf", "-ptq1_0.gguf"];
/// Sidecar files the script never treats as the model.
const NOT_A_MODEL: [&str; 3] = ["mmproj", "dspark", "kv-bias"];
const PROJECTOR_MARKER: &str = "mmproj";
/// `general.architecture` of llama.cpp multimodal projectors.
const PROJECTOR_ARCH: &str = "clip";
const MAX_RELEASE_FILE_BYTES: u64 = 4096;
/// `general.architecture` is the first key llama.cpp writes, so a small
/// prefix of the file is enough; the limit bounds work on hostile files.
const MAX_GGUF_HEADER_BYTES: u64 = 1024 * 1024;
const MAX_GGUF_KEYS: u64 = 4096;

/// A validated install. All paths are canonical and inside `root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub root: PathBuf,
    pub cuda_dir: PathBuf,
    pub exe: PathBuf,
    pub impl_dll: PathBuf,
    pub model: PathBuf,
    pub model_bytes: u64,
    pub mmproj: PathBuf,
    pub release: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSummary {
    pub root: String,
    pub release: Option<String>,
    pub model_file: String,
    pub model_bytes: u64,
    pub mmproj_file: String,
}

impl Install {
    pub fn summary(&self) -> InstallSummary {
        InstallSummary {
            root: display(&self.root),
            release: self.release.clone(),
            model_file: file_name(&self.model),
            model_bytes: self.model_bytes,
            mmproj_file: file_name(&self.mmproj),
        }
    }
}

/// Messages are shown to the user as they are, so they are in Russian.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    #[error("Нет доступа к {0}: {1}")]
    Inaccessible(String, String),
    #[error("{0} — не папка")]
    NotADirectory(String),
    #[error("Сетевые пути и пути устройств не поддерживаются: {0}")]
    UnsupportedPath(String),
    #[error("Не найден обязательный файл: {0}")]
    Missing(String),
    #[error("{0} указывает за пределы выбранной папки")]
    OutsideRoot(String),
    #[error(
        "Не найдена папка модели {0}. Выберите корневую папку Bonsai-demo, в которой есть models\\bonsai25-gguf\\27B"
    )]
    NoModelDir(String),
    #[error("В папке {0} нет модели *-PTQ1_0-mtp.gguf или *-PTQ1_0.gguf")]
    NoModel(String),
    #[error("В папке {0} нет vision-проектора *mmproj*.gguf для модели {1}")]
    NoProjector(String, String),
    #[error("{0} не является vision-проектором: архитектура GGUF «{1}», ожидается «clip»")]
    NotAProjector(String, String),
    #[error("{0} не является моделью: это vision-проектор (архитектура GGUF «clip»)")]
    ModelIsProjector(String),
    #[error("{0} не является файлом GGUF")]
    NotGguf(String),
    #[error("Не удалось прочитать заголовок GGUF {0}: {1}")]
    BadGgufHeader(String, String),
}

/// Validates `root` as a Bonsai install without modifying it. Model and
/// projector are chosen the way `scripts\start_llama_server.ps1` does for its
/// defaults on CUDA, with stricter checks on the projector.
pub fn validate(root: &Path) -> Result<Install, InstallError> {
    let root = canonical(root)?;
    if !root.is_dir() {
        return Err(InstallError::NotADirectory(display(&root)));
    }
    reject_unsupported(&root)?;
    let cuda_dir = inside(&root, &root.join("bin").join("cuda"))?;
    let exe = required_file(&root, &cuda_dir.join(SERVER_EXE))?;
    let impl_dll = required_file(&root, &cuda_dir.join(SERVER_IMPL_DLL))?;
    let release = read_release(&cuda_dir.join(RELEASE_FILE));

    let model_dir = MODEL_DIR
        .iter()
        .fold(root.clone(), |dir, part| dir.join(part));
    let model_dir = inside(&root, &model_dir)
        .ok()
        .filter(|dir| dir.is_dir())
        .ok_or_else(|| InstallError::NoModelDir(display(&model_dir)))?;
    let names = gguf_names(&model_dir);

    let model_name =
        pick_model(&names).ok_or_else(|| InstallError::NoModel(display(&model_dir)))?;
    let model = required_file(&root, &model_dir.join(model_name))?;
    if gguf_architecture(&model)?.as_deref() == Some(PROJECTOR_ARCH) {
        return Err(InstallError::ModelIsProjector(display(&model)));
    }

    let mmproj = pick_projector(&root, &model_dir, &names, model_name)?;
    let model_bytes = fs::metadata(&model)
        .map_err(|e| InstallError::Inaccessible(display(&model), e.to_string()))?
        .len();
    Ok(Install {
        root,
        cuda_dir,
        exe,
        impl_dll,
        model,
        model_bytes,
        mmproj,
        release,
    })
}

/// `*.gguf` file names directly inside `dir`, in case-insensitive order (the
/// order `Get-ChildItem` lists them on NTFS).
fn gguf_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .is_ok_and(|t| t.is_file() || t.is_symlink())
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.to_ascii_lowercase().ends_with(".gguf"))
        .collect();
    names.sort_by_key(|name| name.to_ascii_lowercase());
    names
}

fn pick_model(names: &[String]) -> Option<&str> {
    MODEL_SUFFIXES.iter().find_map(|suffix| {
        names.iter().map(String::as_str).find(|name| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(suffix) && !NOT_A_MODEL.iter().any(|m| lower.contains(m))
        })
    })
}

/// A projector belongs to the model when the part of its name before
/// `mmproj` is empty or is the start of the model name, e.g.
/// `Ternary-Bonsai-2.5-27B-mmproj-Q8_0.gguf` for
/// `Ternary-Bonsai-2.5-27B-PTQ1_0-mtp.gguf`. Its GGUF header must also say
/// it is a projector, so an arbitrary GGUF file is never passed as one.
fn pick_projector(
    root: &Path,
    model_dir: &Path,
    names: &[String],
    model_name: &str,
) -> Result<PathBuf, InstallError> {
    let model_lower = model_name.to_ascii_lowercase();
    let candidates = names.iter().filter(|name| {
        let lower = name.to_ascii_lowercase();
        lower.find(PROJECTOR_MARKER).is_some_and(|at| {
            let prefix = lower[..at].trim_end_matches(['-', '_', '.']);
            prefix.is_empty() || model_lower.starts_with(&format!("{prefix}-"))
        })
    });
    let mut rejected: Option<(PathBuf, String)> = None;
    for name in candidates {
        let path = required_file(root, &model_dir.join(name))?;
        match gguf_architecture(&path)? {
            Some(arch) if arch == PROJECTOR_ARCH => return Ok(path),
            arch if rejected.is_none() => {
                rejected = Some((path, arch.unwrap_or_else(|| "не указана".to_owned())));
            }
            _ => {}
        }
    }
    Err(match rejected {
        Some((path, arch)) => InstallError::NotAProjector(display(&path), arch),
        None => InstallError::NoProjector(display(model_dir), model_name.to_owned()),
    })
}

/// Canonicalises a path and, on Windows, turns the verbatim `\\?\C:\` form
/// back into `C:\` so that child processes and users see ordinary paths.
pub fn canonical(path: &Path) -> Result<PathBuf, InstallError> {
    let resolved = fs::canonicalize(path)
        .map_err(|e| InstallError::Inaccessible(path.display().to_string(), e.to_string()))?;
    Ok(strip_verbatim(resolved))
}

#[cfg(windows)]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

#[cfg(not(windows))]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    path
}

/// Only local drive paths are accepted on Windows: UNC shares and device
/// namespaces (`\\?\`, `\\.\`) keep their prefix after canonicalisation.
fn reject_unsupported(root: &Path) -> Result<(), InstallError> {
    if cfg!(windows) && root.to_string_lossy().starts_with(r"\\") {
        return Err(InstallError::UnsupportedPath(display(root)));
    }
    Ok(())
}

/// Canonicalises `path` and requires it to stay inside `root`, which catches
/// `..`, symlinks and junctions that lead elsewhere.
fn inside(root: &Path, path: &Path) -> Result<PathBuf, InstallError> {
    let resolved = canonical(path).map_err(|_| InstallError::Missing(display(path)))?;
    if !resolved.starts_with(root) {
        return Err(InstallError::OutsideRoot(display(path)));
    }
    Ok(resolved)
}

fn required_file(root: &Path, path: &Path) -> Result<PathBuf, InstallError> {
    let resolved = inside(root, path)?;
    if !resolved.is_file() {
        return Err(InstallError::Missing(display(path)));
    }
    Ok(resolved)
}

fn read_release(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_RELEASE_FILE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Reads `general.architecture` from a GGUF header (versions 2 and 3).
/// Returns `None` when the header has no such key.
fn gguf_architecture(path: &Path) -> Result<Option<String>, InstallError> {
    let file = fs::File::open(path)
        .map_err(|e| InstallError::Inaccessible(display(path), e.to_string()))?;
    let mut reader = BufReader::new(file).take(MAX_GGUF_HEADER_BYTES);
    let mut magic = [0_u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|_| InstallError::NotGguf(display(path)))?;
    if &magic != b"GGUF" {
        return Err(InstallError::NotGguf(display(path)));
    }
    let bad = |reason: String| InstallError::BadGgufHeader(display(path), reason);
    let mut header = GgufReader(&mut reader);
    let version = header.u32().map_err(&bad)?;
    if !(2..=3).contains(&version) {
        return Err(bad(format!("неподдерживаемая версия {version}")));
    }
    let _tensors = header.u64().map_err(&bad)?;
    let keys = header.u64().map_err(&bad)?;
    for _ in 0..keys.min(MAX_GGUF_KEYS) {
        let key = header.string().map_err(&bad)?;
        let kind = header.u32().map_err(&bad)?;
        if key == "general.architecture" && kind == GGUF_STRING {
            return header.string().map(Some).map_err(&bad);
        }
        header.skip_value(kind, 0).map_err(&bad)?;
    }
    Ok(None)
}

const GGUF_STRING: u32 = 8;
const GGUF_ARRAY: u32 = 9;

struct GgufReader<'a, R: Read>(&'a mut R);

impl<R: Read> GgufReader<'_, R> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut buf = [0_u8; N];
        self.0
            .read_exact(&mut buf)
            .map_err(|_| "заголовок обрывается или слишком велик".to_owned())?;
        Ok(buf)
    }

    fn u32(&mut self) -> Result<u32, String> {
        self.bytes::<4>().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, String> {
        self.bytes::<8>().map(u64::from_le_bytes)
    }

    fn string(&mut self) -> Result<String, String> {
        let len = self.u64()?;
        if len > MAX_GGUF_HEADER_BYTES {
            return Err("слишком длинная строка".to_owned());
        }
        let mut buf = Vec::new();
        let read = (&mut *self.0)
            .take(len)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        if read as u64 != len {
            return Err("заголовок обрывается или слишком велик".to_owned());
        }
        String::from_utf8(buf).map_err(|_| "строка не в UTF-8".to_owned())
    }

    fn skip(&mut self, len: u64) -> Result<(), String> {
        let skipped = std::io::copy(&mut (&mut *self.0).take(len), &mut std::io::sink())
            .map_err(|e| e.to_string())?;
        if skipped != len {
            return Err("заголовок обрывается или слишком велик".to_owned());
        }
        Ok(())
    }

    fn skip_value(&mut self, kind: u32, depth: u8) -> Result<(), String> {
        match kind {
            0 | 1 | 7 => self.skip(1),
            2 | 3 => self.skip(2),
            4..=6 => self.skip(4),
            10..=12 => self.skip(8),
            GGUF_STRING => {
                let len = self.u64()?;
                self.skip(len)
            }
            GGUF_ARRAY if depth == 0 => {
                let item = self.u32()?;
                let count = self.u64()?;
                for _ in 0..count {
                    self.skip_value(item, depth + 1)?;
                }
                Ok(())
            }
            other => Err(format!("неизвестный тип значения {other}")),
        }
    }
}

pub fn display(path: &Path) -> String {
    path.display().to_string()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Owner's install (PowerShell listing, 2026-12-15):
    /// `models\bonsai25-gguf\27B\Ternary-Bonsai-2.5-27B-{mmproj-Q8_0,PQ2_0-mtp,PTQ1_0-mtp}.gguf`.
    const REAL_MODEL: &str = "Ternary-Bonsai-2.5-27B-PTQ1_0-mtp.gguf";
    const REAL_OTHER_BAND: &str = "Ternary-Bonsai-2.5-27B-PQ2_0-mtp.gguf";
    const REAL_PROJECTOR: &str = "Ternary-Bonsai-2.5-27B-mmproj-Q8_0.gguf";

    /// Minimal GGUF v3 header: optional extra keys first, then `general.architecture`.
    pub(crate) fn gguf(arch: &str, extra_keys: &[(&str, u32, Vec<u8>)]) -> Vec<u8> {
        fn string(out: &mut Vec<u8>, text: &str) {
            out.extend_from_slice(&(text.len() as u64).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        let mut out = b"GGUF".to_vec();
        out.extend_from_slice(&3_u32.to_le_bytes());
        out.extend_from_slice(&0_u64.to_le_bytes());
        out.extend_from_slice(&(extra_keys.len() as u64 + 1).to_le_bytes());
        for (key, kind, value) in extra_keys {
            string(&mut out, key);
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(value);
        }
        string(&mut out, "general.architecture");
        out.extend_from_slice(&GGUF_STRING.to_le_bytes());
        string(&mut out, arch);
        out
    }

    pub(crate) fn model_dir(root: &Path) -> PathBuf {
        root.join("models").join("bonsai25-gguf").join("27B")
    }

    /// Builds the owner's real install layout with tiny GGUF headers.
    pub(crate) fn fake_install(root: &Path) {
        let cuda = root.join("bin").join("cuda");
        let models = model_dir(root);
        fs::create_dir_all(&cuda).expect("cuda dir");
        fs::create_dir_all(&models).expect("models dir");
        fs::write(cuda.join(SERVER_EXE), b"exe").expect("exe");
        fs::write(cuda.join(SERVER_IMPL_DLL), b"dll").expect("dll");
        fs::write(cuda.join(RELEASE_FILE), "prism-b12368-cefef7c cuda-13.3\n").expect("release");
        fs::write(models.join(REAL_OTHER_BAND), gguf("qwen35", &[])).expect("other band");
        fs::write(models.join(REAL_MODEL), gguf("qwen35", &[])).expect("model");
        fs::write(models.join(REAL_PROJECTOR), gguf("clip", &[])).expect("mmproj");
    }

    fn error_of(root: &Path) -> InstallError {
        validate(root).expect_err("validation must fail")
    }

    #[test]
    fn validates_layout_in_path_with_spaces_and_cyrillic() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("Локальный ИИ").join("Bonsai demo");
        fake_install(&root);
        let install = validate(&root).expect("valid");
        assert!(install.exe.ends_with("bin/cuda/llama-server.exe") || cfg!(windows));
        assert_eq!(file_name(&install.model), REAL_MODEL);
        assert_eq!(file_name(&install.mmproj), REAL_PROJECTOR);
        assert_eq!(
            install.release.as_deref(),
            Some("prism-b12368-cefef7c cuda-13.3")
        );
        assert_eq!(install.model_bytes, gguf("qwen35", &[]).len() as u64);
        assert!(install.model.starts_with(&install.root));
        assert!(install.mmproj.starts_with(&install.root));
    }

    /// Regression: v0.2.0 required the projector name to start with `mmproj`
    /// and rejected the real `Ternary-Bonsai-2.5-27B-mmproj-Q8_0.gguf`.
    #[test]
    fn real_bonsai_projector_name_is_accepted() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let install = validate(dir.path()).expect("valid");
        assert_eq!(file_name(&install.mmproj), REAL_PROJECTOR);
    }

    #[test]
    fn model_order_follows_the_script() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let models = model_dir(dir.path());
        // Without the -mtp file the plain PTQ1_0 file is used, never PQ2_0.
        fs::remove_file(models.join(REAL_MODEL)).expect("rm");
        let plain = "Ternary-Bonsai-2.5-27B-PTQ1_0.gguf";
        fs::write(models.join(plain), gguf("qwen35", &[])).expect("plain");
        assert_eq!(
            file_name(&validate(dir.path()).expect("valid").model),
            plain
        );
        // With both, -mtp wins regardless of letter case.
        let upper_mtp = "TERNARY-BONSAI-2.5-27B-PTQ1_0-MTP.GGUF";
        fs::write(models.join(upper_mtp), gguf("qwen35", &[])).expect("mtp");
        assert_eq!(
            file_name(&validate(dir.path()).expect("valid").model),
            upper_mtp
        );
    }

    #[test]
    fn only_pq2_0_band_is_not_used() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::remove_file(model_dir(dir.path()).join(REAL_MODEL)).expect("rm");
        let error = error_of(dir.path());
        assert!(matches!(error, InstallError::NoModel(_)), "{error}");
        assert!(error.to_string().starts_with("В папке "), "{error}");
    }

    #[test]
    fn sidecar_files_are_never_the_model() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let models = model_dir(dir.path());
        fs::remove_file(models.join(REAL_MODEL)).expect("rm");
        for name in [
            "A-dspark-dflash-PTQ1_0.gguf",
            "A-kv-bias-PTQ1_0-mtp.gguf",
            "A-mmproj-PTQ1_0.gguf",
        ] {
            fs::write(models.join(name), gguf("qwen35", &[])).expect("sidecar");
        }
        assert!(matches!(error_of(dir.path()), InstallError::NoModel(_)));
    }

    #[test]
    fn plain_mmproj_name_is_accepted() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let models = model_dir(dir.path());
        fs::remove_file(models.join(REAL_PROJECTOR)).expect("rm");
        fs::write(models.join("mmproj-Q8_0.gguf"), gguf("clip", &[])).expect("mmproj");
        let install = validate(dir.path()).expect("valid");
        assert_eq!(file_name(&install.mmproj), "mmproj-Q8_0.gguf");
    }

    #[test]
    fn projector_of_another_model_is_not_used() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let models = model_dir(dir.path());
        fs::remove_file(models.join(REAL_PROJECTOR)).expect("rm");
        fs::write(
            models.join("Other-Model-9B-mmproj-F16.gguf"),
            gguf("clip", &[]),
        )
        .expect("foreign");
        let error = error_of(dir.path());
        assert!(matches!(error, InstallError::NoProjector(..)), "{error}");
        assert!(error.to_string().contains("vision-проектора"), "{error}");
    }

    #[test]
    fn gguf_named_like_a_projector_must_be_a_projector() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::write(
            model_dir(dir.path()).join(REAL_PROJECTOR),
            gguf("llama", &[]),
        )
        .expect("fake");
        let error = error_of(dir.path());
        assert!(
            matches!(&error, InstallError::NotAProjector(_, arch) if arch == "llama"),
            "{error}"
        );
    }

    #[test]
    fn valid_projector_after_an_invalid_one_is_used() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let models = model_dir(dir.path());
        fs::write(
            models.join("Ternary-Bonsai-2.5-27B-mmproj-A.gguf"),
            gguf("llama", &[]),
        )
        .expect("bad");
        assert_eq!(
            file_name(&validate(dir.path()).expect("valid").mmproj),
            REAL_PROJECTOR
        );
    }

    #[test]
    fn model_that_is_a_projector_is_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::write(model_dir(dir.path()).join(REAL_MODEL), gguf("clip", &[])).expect("clip");
        assert!(matches!(
            error_of(dir.path()),
            InstallError::ModelIsProjector(_)
        ));
    }

    #[test]
    fn architecture_is_found_after_other_keys_and_arrays() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("x.gguf");
        let mut tokens = Vec::new();
        tokens.extend_from_slice(&GGUF_STRING.to_le_bytes());
        tokens.extend_from_slice(&2_u64.to_le_bytes());
        for token in ["a", "bc"] {
            tokens.extend_from_slice(&(token.len() as u64).to_le_bytes());
            tokens.extend_from_slice(token.as_bytes());
        }
        let extra = [
            ("general.alignment", 4, 32_u32.to_le_bytes().to_vec()),
            ("tokenizer.tokens", GGUF_ARRAY, tokens),
            ("general.flag", 7, vec![1]),
        ];
        fs::write(&path, gguf("clip", &extra)).expect("write");
        assert_eq!(
            gguf_architecture(&path).expect("read").as_deref(),
            Some("clip")
        );
    }

    #[test]
    fn broken_gguf_headers_are_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("x.gguf");
        let mut truncated = gguf("clip", &[]);
        truncated.truncate(truncated.len() - 2);
        fs::write(&path, truncated).expect("write");
        assert!(matches!(
            gguf_architecture(&path),
            Err(InstallError::BadGgufHeader(..))
        ));

        let mut huge = b"GGUF".to_vec();
        huge.extend_from_slice(&3_u32.to_le_bytes());
        huge.extend_from_slice(&0_u64.to_le_bytes());
        huge.extend_from_slice(&1_u64.to_le_bytes());
        huge.extend_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&path, huge).expect("write");
        assert!(matches!(
            gguf_architecture(&path),
            Err(InstallError::BadGgufHeader(..))
        ));

        let mut old = b"GGUF".to_vec();
        old.extend_from_slice(&1_u32.to_le_bytes());
        fs::write(&path, old).expect("write");
        assert!(matches!(
            gguf_architecture(&path),
            Err(InstallError::BadGgufHeader(..))
        ));
    }

    #[test]
    fn missing_model_folder_is_explained() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::remove_dir_all(dir.path().join("models")).expect("rm");
        let error = error_of(dir.path());
        assert!(matches!(error, InstallError::NoModelDir(_)), "{error}");
        assert!(error.to_string().contains("bonsai25-gguf"), "{error}");
    }

    #[test]
    fn missing_impl_dll_is_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::remove_file(dir.path().join("bin/cuda").join(SERVER_IMPL_DLL)).expect("rm");
        assert!(matches!(
            validate(dir.path()),
            Err(InstallError::Missing(_))
        ));
    }

    #[test]
    fn missing_model_and_projector_are_reported() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let models = model_dir(dir.path());
        fs::remove_file(models.join(REAL_PROJECTOR)).expect("rm");
        assert!(matches!(
            error_of(dir.path()),
            InstallError::NoProjector(..)
        ));
        fs::remove_file(models.join(REAL_MODEL)).expect("rm");
        assert!(matches!(error_of(dir.path()), InstallError::NoModel(_)));
    }

    #[test]
    fn non_gguf_model_is_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::write(model_dir(dir.path()).join(REAL_MODEL), b"<html>").expect("overwrite");
        assert!(matches!(
            validate(dir.path()),
            Err(InstallError::NotGguf(_))
        ));
    }

    #[test]
    fn file_or_missing_root_is_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        let file = dir.path().join("file.txt");
        fs::write(&file, b"x").expect("file");
        assert!(matches!(
            validate(&file),
            Err(InstallError::NotADirectory(_))
        ));
        assert!(matches!(
            validate(&dir.path().join("absent")),
            Err(InstallError::Inaccessible(..))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn executable_symlinked_outside_root_is_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("install");
        fake_install(&root);
        let outside = dir.path().join("evil.exe");
        fs::write(&outside, b"x").expect("outside");
        let exe = root.join("bin/cuda").join(SERVER_EXE);
        fs::remove_file(&exe).expect("rm");
        std::os::unix::fs::symlink(&outside, &exe).expect("symlink");
        assert!(matches!(validate(&root), Err(InstallError::OutsideRoot(_))));
    }

    #[cfg(unix)]
    #[test]
    fn projector_symlinked_outside_root_is_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("install");
        fake_install(&root);
        let outside = dir.path().join("elsewhere.gguf");
        fs::write(&outside, gguf("clip", &[])).expect("outside");
        let projector = model_dir(&root).join(REAL_PROJECTOR);
        fs::remove_file(&projector).expect("rm");
        std::os::unix::fs::symlink(&outside, &projector).expect("symlink");
        assert!(matches!(validate(&root), Err(InstallError::OutsideRoot(_))));
    }

    #[test]
    fn validation_does_not_modify_the_install() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        let before = snapshot(dir.path());
        validate(dir.path()).expect("valid");
        assert_eq!(snapshot(dir.path()), before);
    }

    /// Files only, with metadata read from the file itself: NTFS updates the
    /// copies of timestamps kept in parent directory listings lazily, so
    /// directory-listing metadata is not a reliable "unchanged" signal.
    fn snapshot(root: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).expect("read").flatten() {
                let path = entry.path();
                let meta = fs::metadata(&path).expect("meta");
                if meta.is_dir() {
                    stack.push(path);
                } else {
                    let bytes = fs::read(&path).expect("content");
                    out.push((path, meta.len(), meta.modified().expect("mtime"), bytes));
                }
            }
        }
        out.sort();
        out
    }
}
