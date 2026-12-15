//! Spawning and owning runtime processes.
//!
//! Every process is created inside its own Windows Job Object (process group
//! on Unix, used only for development) with kill-on-close: process-wrap
//! creates it suspended, assigns it to the job and only then resumes it, and
//! terminates it if assignment fails. If the application dies, the OS closes
//! the job handle and kills the whole tree.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::sync::watch;

/// `CREATE_NO_WINDOW`: the console server must not open a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Environment and working directory for a child process. The environment is
/// complete: nothing is inherited from the application.
#[derive(Clone)]
pub struct ProbeCommand {
    pub env: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
}

impl std::fmt::Debug for ProbeCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Values may hold the API key; only names are printed.
        let names: Vec<_> = self.env.iter().map(|(name, _)| name).collect();
        f.debug_struct("ProbeCommand")
            .field("env", &names)
            .field("cwd", &self.cwd)
            .finish()
    }
}

fn wrap_command(program: &Path, args: &[OsString], base: &ProbeCommand) -> CommandWrap {
    let mut wrapped = CommandWrap::with_new(program, |command| {
        command
            .args(args)
            .env_clear()
            .envs(base.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&base.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    #[cfg(windows)]
    {
        use process_wrap::tokio::{CreationFlags, JobObject};
        wrapped
            .wrap(CreationFlags(CREATE_NO_WINDOW))
            .wrap(JobObject);
    }
    #[cfg(unix)]
    {
        wrapped.wrap(process_wrap::tokio::ProcessGroup::leader());
    }
    wrapped.wrap(KillOnDrop);
    wrapped
}

pub fn spawn(
    program: &Path,
    args: &[OsString],
    base: &ProbeCommand,
) -> std::io::Result<Box<dyn ChildWrapper>> {
    wrap_command(program, args, base).spawn()
}

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("{0}")]
    Spawn(std::io::Error),
    #[error("не завершился за {0:?}")]
    Timeout(Duration),
    #[error("отменено")]
    Cancelled,
    #[error("вывод больше {0} байт")]
    TooLarge(usize),
    #[error("{0}")]
    Io(std::io::Error),
}

/// Runs a short-lived command and returns stdout followed by stderr. On
/// timeout or cancellation the process tree is killed and its exit awaited.
pub async fn capture(
    program: &Path,
    args: &[&str],
    base: &ProbeCommand,
    timeout: Duration,
    max_bytes: usize,
    cancel: &mut watch::Receiver<bool>,
) -> Result<String, CaptureError> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut child = spawn(program, &args, base).map_err(CaptureError::Spawn)?;
    let stdout = child.stdout().take();
    let stderr = child.stderr().take();
    let collect = async {
        let (out, err) = tokio::join!(
            read_limited(stdout, max_bytes),
            read_limited(stderr, max_bytes)
        );
        let status = child.wait().await.map_err(CaptureError::Io)?;
        Ok::<_, CaptureError>((out?, err?, status))
    };
    let outcome = tokio::select! {
        result = tokio::time::timeout(timeout, collect) => match result {
            Ok(inner) => inner,
            Err(_) => Err(CaptureError::Timeout(timeout)),
        },
        () = cancelled(cancel) => Err(CaptureError::Cancelled),
    };
    match outcome {
        Ok((mut out, err, _status)) => {
            out.extend_from_slice(b"\n");
            out.extend_from_slice(&err);
            Ok(String::from_utf8_lossy(&out).into_owned())
        }
        Err(error) => {
            // Confirm the probe is gone before reporting, so no owned process
            // outlives the operation that started it.
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
            Err(error)
        }
    }
}

/// Resolves once `cancel` is set; never resolves if the sender is gone
/// without cancelling.
pub async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    loop {
        if *cancel.borrow_and_update() {
            return;
        }
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn read_limited<R: AsyncRead + Unpin>(
    reader: Option<R>,
    max_bytes: usize,
) -> Result<Vec<u8>, CaptureError> {
    let Some(reader) = reader else {
        return Ok(Vec::new());
    };
    let mut buffer = Vec::new();
    let limit = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    reader
        .take(limit)
        .read_to_end(&mut buffer)
        .await
        .map_err(CaptureError::Io)?;
    if buffer.len() > max_bytes {
        return Err(CaptureError::TooLarge(max_bytes));
    }
    Ok(buffer)
}

/// Reads one line of at most `max` bytes into `line` (without the newline).
/// Longer lines are truncated and the rest is discarded, so a stream without
/// newlines cannot grow memory. Returns `Ok(false)` at end of stream.
pub async fn read_capped_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<bool> {
    line.clear();
    let mut read_any = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(read_any);
        }
        read_any = true;
        let (chunk, found_newline) = match available.iter().position(|&b| b == b'\n') {
            Some(index) => (&available[..index], Some(index)),
            None => (available, None),
        };
        let room = max.saturating_sub(line.len());
        line.extend_from_slice(&chunk[..chunk.len().min(room)]);
        let consumed = found_newline.map_or(available.len(), |index| index + 1);
        reader.consume(consumed);
        if found_newline.is_some() {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(true);
        }
    }
}

/// Forwards each capped line of `stream` to `sink` until end of stream.
pub async fn pump_lines<R, F>(stream: R, max_line: usize, mut sink: F)
where
    R: AsyncRead + Unpin,
    F: FnMut(&str),
{
    let mut reader = BufReader::new(stream);
    let mut line = Vec::with_capacity(256);
    while let Ok(true) = read_capped_line(&mut reader, &mut line, max_line).await {
        sink(&String::from_utf8_lossy(&line));
    }
}

/// Owns the child process: waits for it and kills the whole tree when asked
/// or when the handle is dropped (for example if the supervisor is lost).
#[derive(Debug)]
pub struct ProcessHandle {
    pid: u32,
    kill: watch::Sender<u64>,
}

impl ProcessHandle {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Requests termination of the whole tree. Safe to repeat.
    pub fn kill(&self) {
        self.kill.send_modify(|requests| *requests += 1);
    }
}

/// Starts the owner task. `on_exit` runs once, after the leader exited and the
/// Job Object is empty (Windows) - that is the confirmed end of the tree.
pub fn own(
    mut child: Box<dyn ChildWrapper>,
    on_exit: impl FnOnce(String) + Send + 'static,
) -> Option<ProcessHandle> {
    let pid = child.id()?;
    let (kill, mut kill_rx) = watch::channel(0_u64);
    tokio::spawn(async move {
        let mut handle_alive = true;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status,
                changed = kill_rx.changed(), if handle_alive => {
                    if changed.is_err() {
                        handle_alive = false;
                    }
                    if let Err(error) = child.start_kill() {
                        tracing::warn!(%error, pid, "terminating runtime process tree failed");
                    }
                }
            }
        };
        let text = match status {
            Ok(status) => status.to_string(),
            Err(error) => format!("ожидание завершения не выполнено: {error}"),
        };
        on_exit(text);
    });
    Some(ProcessHandle { pid, kill })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn lines_of(input: &[u8], max: usize) -> Vec<String> {
        let mut reader = BufReader::with_capacity(4, input);
        let mut line = Vec::new();
        let mut out = Vec::new();
        while read_capped_line(&mut reader, &mut line, max)
            .await
            .expect("read")
        {
            out.push(String::from_utf8_lossy(&line).into_owned());
        }
        out
    }

    #[tokio::test]
    async fn splits_lines_and_strips_crlf() {
        assert_eq!(
            lines_of(b"one\r\ntwo\nthree", 100).await,
            vec!["one", "two", "three"]
        );
    }

    #[tokio::test]
    async fn long_lines_are_truncated_and_the_rest_discarded() {
        let mut input = vec![b'x'; 10_000];
        input.extend_from_slice(b"\nnext\n");
        let lines = lines_of(&input, 16).await;
        assert_eq!(lines, vec!["x".repeat(16), "next".to_owned()]);
    }

    #[tokio::test]
    async fn read_limited_rejects_oversized_output() {
        let data: &[u8] = &[b'a'; 100];
        let error = read_limited(Some(data), 10).await.expect_err("too large");
        assert!(matches!(error, CaptureError::TooLarge(10)));
        let ok = read_limited(Some(data), 100).await.expect("fits");
        assert_eq!(ok.len(), 100);
    }
}
