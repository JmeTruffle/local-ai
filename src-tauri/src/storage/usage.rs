//! Size of the data folder for the "Хранение данных" settings row. Runs on a
//! blocking thread; links and junctions are not followed, so a reparse point
//! inside `data\` can never make the count walk outside it.

use std::fs;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::legacy::{MIGRATED_FROM_PREFIX, MIGRATION_RECORD};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    pub data_dir: String,
    pub bytes: u64,
    pub files: u64,
    /// Some entries could not be read; `bytes` is then a lower bound.
    pub incomplete: bool,
    pub computed_at_ms: u64,
    /// The AppData folder the data was migrated from, if it was.
    pub migrated_from: Option<String>,
}

pub fn measure(root: &Path) -> StorageUsage {
    let (bytes, files, incomplete) = folder_size(root);
    StorageUsage {
        data_dir: root.display().to_string(),
        bytes,
        files,
        incomplete,
        computed_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        migrated_from: migrated_from(root),
    }
}

/// Allows one walk of the data folder at a time. A request that arrives while
/// a walk is running waits for it and gets its result instead of starting a
/// second, duplicate walk; a request after it finished walks again.
pub struct SingleScan {
    last: Mutex<Option<(Instant, StorageUsage)>>,
}

impl SingleScan {
    pub const fn new() -> Self {
        Self {
            last: Mutex::new(None),
        }
    }

    pub fn measure(&self, root: &Path) -> StorageUsage {
        self.run(|| measure(root))
    }

    fn run(&self, scan: impl FnOnce() -> StorageUsage) -> StorageUsage {
        let requested = Instant::now();
        // A panic in an earlier walk leaves no partial state worth refusing.
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((finished, usage)) = last.as_ref()
            && *finished >= requested
        {
            return usage.clone();
        }
        let usage = scan();
        *last = Some((Instant::now(), usage.clone()));
        usage
    }
}

/// Total size of regular files under `root`, without following links.
fn folder_size(root: &Path) -> (u64, u64, bool) {
    let (mut bytes, mut files, mut incomplete) = (0u64, 0u64, false);
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            incomplete = true;
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                incomplete = true;
                continue;
            };
            // symlink_metadata: std reports Windows junctions as symlinks too.
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                incomplete = true;
                continue;
            };
            let kind = meta.file_type();
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                bytes = bytes.saturating_add(meta.len());
                files += 1;
            }
        }
    }
    (bytes, files, incomplete)
}

fn migrated_from(root: &Path) -> Option<String> {
    let record = fs::read_to_string(root.join(MIGRATION_RECORD)).ok()?;
    let source = record
        .lines()
        .next()?
        .strip_prefix(MIGRATED_FROM_PREFIX)?
        .trim();
    (!source.is_empty()).then(|| source.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::Duration;

    #[test]
    fn concurrent_requests_share_one_walk_and_a_later_request_walks_again() {
        let scans = Arc::new(SingleScan::new());
        let walks = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(4));
        let fake = |walks: &AtomicUsize| {
            let n = walks.fetch_add(1, Ordering::SeqCst) as u64 + 1;
            std::thread::sleep(Duration::from_millis(200));
            StorageUsage {
                data_dir: "data".into(),
                bytes: n,
                files: n,
                incomplete: false,
                computed_at_ms: n,
                migrated_from: None,
            }
        };
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let (scans, walks, start) = (scans.clone(), walks.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    scans.run(|| fake(&walks)).bytes
                })
            })
            .collect();
        let results: Vec<u64> = threads
            .into_iter()
            .map(|t| t.join().expect("join"))
            .collect();
        assert_eq!(
            walks.load(Ordering::SeqCst),
            1,
            "no parallel duplicate walks"
        );
        assert_eq!(results, vec![1; 4]);
        assert_eq!(
            scans.run(|| fake(&walks)).bytes,
            2,
            "a new request gets fresh data"
        );
    }

    #[test]
    fn counts_files_in_nested_folders() {
        let dir = tempfile::tempdir().expect("temp");
        fs::write(dir.path().join("a.bin"), vec![0u8; 1000]).expect("a");
        fs::create_dir_all(dir.path().join("webview/EBWebView")).expect("dirs");
        fs::write(dir.path().join("webview/EBWebView/b.bin"), vec![0u8; 24]).expect("b");
        let usage = measure(dir.path());
        assert_eq!(
            (usage.bytes, usage.files, usage.incomplete),
            (1024, 2, false)
        );
        assert_eq!(usage.migrated_from, None);
        assert!(usage.computed_at_ms > 0);
    }

    #[test]
    fn missing_folder_is_reported_as_incomplete_not_as_an_error() {
        let dir = tempfile::tempdir().expect("temp");
        let usage = measure(&dir.path().join("absent"));
        assert_eq!((usage.bytes, usage.files, usage.incomplete), (0, 0, true));
    }

    #[test]
    fn migration_source_is_read_from_the_record() {
        let dir = tempfile::tempdir().expect("temp");
        fs::write(
            dir.path().join(MIGRATION_RECORD),
            "Данные перенесены из C:\\Users\\Владелец\\AppData\\Roaming\\com.jmetruffle.localai\nИсходная папка не изменена.\n",
        )
        .expect("record");
        assert_eq!(
            measure(dir.path()).migrated_from.as_deref(),
            Some("C:\\Users\\Владелец\\AppData\\Roaming\\com.jmetruffle.localai")
        );
        fs::write(dir.path().join(MIGRATION_RECORD), "что-то другое\n").expect("record");
        assert_eq!(measure(dir.path()).migrated_from, None);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed_outside_the_folder() {
        let outside = tempfile::tempdir().expect("outside");
        fs::write(outside.path().join("big.bin"), vec![0u8; 4096]).expect("big");
        let dir = tempfile::tempdir().expect("temp");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).expect("link");
        let usage = measure(dir.path());
        assert_eq!((usage.bytes, usage.files), (0, 0));
    }
}
