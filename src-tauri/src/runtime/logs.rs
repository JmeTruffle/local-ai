//! Bounded runtime logs: a size-rotated file set on disk and a short tail in
//! memory for the UI. The application writes only what the server prints;
//! chat content is never logged by the application.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_LINE_BYTES: usize = 4096;
pub const TAIL_LINES: usize = 500;
const FILE_NAME: &str = "llama-server.log";
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_FILES: usize = 3;
const WRITE_QUEUE: usize = 1024;

/// Last lines of runtime output for the UI.
#[derive(Debug, Default)]
pub struct LogTail {
    lines: Mutex<VecDeque<String>>,
}

impl LogTail {
    pub fn push(&self, line: String) {
        if let Ok(mut lines) = self.lines.lock() {
            if lines.len() == TAIL_LINES {
                lines.pop_front();
            }
            lines.push_back(line);
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines
            .lock()
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn last(&self, count: usize) -> Vec<String> {
        self.lines
            .lock()
            .map(|lines| lines.iter().rev().take(count).rev().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear(&self) {
        if let Ok(mut lines) = self.lines.lock() {
            lines.clear();
        }
    }
}

/// Size-rotated file: `llama-server.log`, `.1.log`, `.2.log` (at most 15 MB).
pub struct RotatingFile {
    dir: PathBuf,
    /// Closed while files are renamed: Windows cannot rename an open file
    /// unless every handle allows it.
    file: Option<BufWriter<File>>,
    written: u64,
    max_bytes: u64,
}

impl RotatingFile {
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        Self::open_with_limit(dir, MAX_FILE_BYTES)
    }

    fn open_with_limit(dir: &Path, max_bytes: u64) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(FILE_NAME);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            file: Some(BufWriter::new(file)),
            written,
            max_bytes,
        })
    }

    fn rotated(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.dir.join(FILE_NAME)
        } else {
            self.dir.join(format!("llama-server.{index}.log"))
        }
    }

    pub fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        let bytes = line.len() as u64 + 1;
        if self.written > 0 && self.written + bytes > self.max_bytes {
            self.rotate()?;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("log file is closed after a failed rotation"))?;
        file.write_all(line.as_bytes())?;
        file.write_all(b"\n")?;
        self.written += bytes;
        Ok(())
    }

    pub fn flush(&mut self) -> std::io::Result<()> {
        self.file.as_mut().map_or(Ok(()), Write::flush)
    }

    fn rotate(&mut self) -> std::io::Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let oldest = self.rotated(MAX_FILES - 1);
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }
        for index in (0..MAX_FILES - 1).rev() {
            let from = self.rotated(index);
            if from.exists() {
                fs::rename(&from, self.rotated(index + 1))?;
            }
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.rotated(0))?;
        self.file = Some(BufWriter::new(file));
        self.written = 0;
        Ok(())
    }
}

/// Producer side used by the output readers. Never blocks: if the writer
/// falls behind, lines are dropped and counted rather than stalling the
/// server's pipes.
#[derive(Clone)]
pub struct LogSink {
    tail: Arc<LogTail>,
    queue: Option<SyncSender<String>>,
    dropped: Arc<Mutex<u64>>,
}

impl LogSink {
    /// Starts a writer thread for `dir`. If the folder cannot be opened, the
    /// tail still works and the problem is reported in it.
    pub fn start(dir: Option<&Path>, tail: Arc<LogTail>) -> Self {
        let dropped = Arc::new(Mutex::new(0));
        let queue = dir.and_then(|dir| match RotatingFile::open(dir) {
            Ok(file) => Some(spawn_writer(file, Arc::clone(&dropped))),
            Err(error) => {
                tail.push(format!(
                    "[local-ai] log file unavailable in {}: {error}",
                    dir.display()
                ));
                None
            }
        });
        Self {
            tail,
            queue,
            dropped,
        }
    }

    pub fn line(&self, stream: &str, text: &str) {
        let line = format!("{} [{stream}] {text}", utc_timestamp(SystemTime::now()));
        self.tail.push(line.clone());
        if let Some(queue) = &self.queue
            && let Err(TrySendError::Full(_)) = queue.try_send(line)
            && let Ok(mut dropped) = self.dropped.lock()
        {
            *dropped += 1;
        }
    }
}

fn spawn_writer(mut file: RotatingFile, dropped: Arc<Mutex<u64>>) -> SyncSender<String> {
    let (sender, receiver) = mpsc::sync_channel::<String>(WRITE_QUEUE);
    std::thread::spawn(move || {
        // Ends when every sender is gone (the output readers finished).
        // Writes everything queued, then flushes once per burst.
        while let Ok(first) = receiver.recv() {
            let mut next = Some(first);
            while let Some(line) = next {
                let lost = dropped
                    .lock()
                    .map(|mut d| std::mem::take(&mut *d))
                    .unwrap_or(0);
                if lost > 0 {
                    let _ = file.write_line(&format!(
                        "[local-ai] {lost} log lines dropped (writer behind)"
                    ));
                }
                if file.write_line(&line).is_err() {
                    return;
                }
                next = receiver.try_recv().ok();
            }
            let _ = file.flush();
        }
        let _ = file.flush();
    });
    sender
}

/// `YYYY-MM-DDTHH:MM:SSZ` without pulling in a date crate.
pub fn utc_timestamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant), valid for the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn timestamp_formats_known_dates() {
        assert_eq!(utc_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        let t = UNIX_EPOCH + Duration::from_secs(1_765_800_000);
        assert_eq!(utc_timestamp(t), "2025-12-15T12:00:00Z");
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400);
        assert_eq!(utc_timestamp(leap), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn tail_keeps_only_the_last_lines() {
        let tail = LogTail::default();
        for i in 0..TAIL_LINES + 10 {
            tail.push(i.to_string());
        }
        let lines = tail.snapshot();
        assert_eq!(lines.len(), TAIL_LINES);
        assert_eq!(lines.first().map(String::as_str), Some("10"));
        assert_eq!(
            tail.last(2),
            vec![(TAIL_LINES + 8).to_string(), (TAIL_LINES + 9).to_string()]
        );
    }

    #[test]
    fn rotation_bounds_total_size() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut file = RotatingFile::open_with_limit(dir.path(), 100).expect("open");
        for i in 0..100 {
            file.write_line(&format!("line {i:04} ..................."))
                .expect("write");
        }
        file.flush().expect("flush");
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .expect("dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "llama-server.1.log",
                "llama-server.2.log",
                "llama-server.log"
            ]
        );
        for name in names {
            let len = fs::metadata(dir.path().join(name)).expect("meta").len();
            assert!(len <= 100, "{len}");
        }
        let newest = fs::read_to_string(dir.path().join("llama-server.log")).expect("read");
        assert!(newest.contains("line 0099"));
    }

    #[test]
    fn unwritable_log_dir_is_reported_in_tail() {
        let dir = tempfile::tempdir().expect("tmp");
        let blocker = dir.path().join("file");
        fs::write(&blocker, b"x").expect("file");
        let tail = Arc::new(LogTail::default());
        let sink = LogSink::start(Some(&blocker.join("logs")), Arc::clone(&tail));
        sink.line("stderr", "hello");
        let lines = tail.snapshot();
        assert!(lines[0].contains("log file unavailable"));
        assert!(lines[1].ends_with("[stderr] hello"));
    }
}
