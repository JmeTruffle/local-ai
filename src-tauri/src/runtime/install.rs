//! Read-only validation of an existing Bonsai (PrismML llama.cpp) install.
//! Nothing here writes to the install directory.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

const SERVER_EXE: &str = "llama-server.exe";
const SERVER_IMPL_DLL: &str = "llama-server-impl.dll";
const RELEASE_FILE: &str = ".llama_release";
const MODEL_MARKER: &str = "ptq1_0";
const MMPROJ_PREFIX: &str = "mmproj";
const MODELS_DIR: &str = "models";
const MAX_MODEL_SEARCH_DEPTH: usize = 4;
const MAX_RELEASE_FILE_BYTES: u64 = 4096;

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

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    #[error("folder {0} is not accessible: {1}")]
    Inaccessible(String, String),
    #[error("{0} is not a folder")]
    NotADirectory(String),
    #[error("network and device paths are not supported: {0}")]
    UnsupportedPath(String),
    #[error("required file is missing: {0}")]
    Missing(String),
    #[error("{0} points outside the selected folder")]
    OutsideRoot(String),
    #[error("no *PTQ1_0*.gguf model found under {0}")]
    NoModel(String),
    #[error("no mmproj*.gguf projector next to the model in {0}")]
    NoProjector(String),
    #[error("{0} is not a GGUF file")]
    NotGguf(String),
}

/// Validates `root` as a Bonsai install without modifying it.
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

    let models_root = root.join(MODELS_DIR);
    let mut candidates = Vec::new();
    collect_gguf(&models_root, 0, &mut candidates);
    candidates.sort();
    let model = candidates
        .iter()
        .find(|path| {
            let name = file_name(path).to_ascii_lowercase();
            name.contains(MODEL_MARKER) && !name.starts_with(MMPROJ_PREFIX)
        })
        .ok_or_else(|| InstallError::NoModel(display(&models_root)))?;
    let model = required_file(&root, model)?;
    let model_dir = model.parent().unwrap_or(&root);
    let mmproj = candidates
        .iter()
        .find(|path| {
            path.parent() == Some(model_dir)
                && file_name(path)
                    .to_ascii_lowercase()
                    .starts_with(MMPROJ_PREFIX)
        })
        .ok_or_else(|| InstallError::NoProjector(display(model_dir)))?;
    let mmproj = required_file(&root, mmproj)?;
    check_gguf(&model)?;
    check_gguf(&mmproj)?;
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

/// Bounded walk that does not descend into symlinked or junctioned folders.
fn collect_gguf(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_MODEL_SEARCH_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            collect_gguf(&path, depth + 1, out);
        } else if (kind.is_file() || kind.is_symlink())
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
        {
            out.push(path);
        }
    }
}

fn check_gguf(path: &Path) -> Result<(), InstallError> {
    let mut magic = [0_u8; 4];
    fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(|e| InstallError::Inaccessible(display(path), e.to_string()))?;
    if &magic != b"GGUF" {
        return Err(InstallError::NotGguf(display(path)));
    }
    Ok(())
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

    /// Builds a fake install layout with tiny GGUF-tagged files.
    pub(crate) fn fake_install(root: &Path) {
        let cuda = root.join("bin").join("cuda");
        let models = root.join("models").join("bonsai25-gguf").join("27B");
        fs::create_dir_all(&cuda).expect("cuda dir");
        fs::create_dir_all(&models).expect("models dir");
        fs::write(cuda.join(SERVER_EXE), b"exe").expect("exe");
        fs::write(cuda.join(SERVER_IMPL_DLL), b"dll").expect("dll");
        fs::write(cuda.join(RELEASE_FILE), "prism-b12368-cefef7c cuda-13.3\n").expect("release");
        fs::write(models.join("Bonsai-27B-PQ2_0-mtp.gguf"), b"GGUF-other").expect("other");
        fs::write(models.join("Bonsai-27B-PTQ1_0-mtp.gguf"), b"GGUF-model").expect("model");
        fs::write(models.join("mmproj-Q8_0.gguf"), b"GGUF-proj").expect("mmproj");
    }

    #[test]
    fn validates_layout_in_path_with_spaces_and_cyrillic() {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("Локальный ИИ").join("Bonsai demo");
        fake_install(&root);
        let install = validate(&root).expect("valid");
        assert!(install.exe.ends_with("bin/cuda/llama-server.exe") || cfg!(windows));
        assert!(file_name(&install.model).contains("PTQ1_0"));
        assert!(file_name(&install.mmproj).starts_with("mmproj"));
        assert_eq!(
            install.release.as_deref(),
            Some("prism-b12368-cefef7c cuda-13.3")
        );
        assert_eq!(install.model_bytes, 10);
        assert!(install.model.starts_with(&install.root));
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
        let models = dir.path().join("models/bonsai25-gguf/27B");
        fs::remove_file(models.join("mmproj-Q8_0.gguf")).expect("rm");
        assert!(matches!(
            validate(dir.path()),
            Err(InstallError::NoProjector(_))
        ));
        fs::remove_file(models.join("Bonsai-27B-PTQ1_0-mtp.gguf")).expect("rm");
        assert!(matches!(
            validate(dir.path()),
            Err(InstallError::NoModel(_))
        ));
    }

    #[test]
    fn non_gguf_model_is_rejected() {
        let dir = tempfile::tempdir().expect("tmp");
        fake_install(dir.path());
        fs::write(
            dir.path()
                .join("models/bonsai25-gguf/27B/Bonsai-27B-PTQ1_0-mtp.gguf"),
            b"<html>",
        )
        .expect("overwrite");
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
