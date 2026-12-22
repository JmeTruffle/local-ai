//! The supervisor is the single owner of the runtime lifecycle. It is an
//! actor: one task owns all state and handles commands one at a time. Long
//! operations (preflight, waiting for readiness, waiting for exit) run in
//! separate tasks and report back as events tagged with a generation, so
//! Stop and Shutdown are always accepted immediately and late events from an
//! older run are ignored.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::capabilities::{self, BuildInfo, Capabilities, ProbeError};
use super::http::{self, Health, LocalHttp};
use super::install::{self, Install};
use super::logs::{LogSink, LogTail, MAX_LINE_BYTES};
use super::ports::{self, ProcessIdentity};
use super::preflight::{self, PreflightReport};
use super::process::{self, CaptureError, ProcessHandle};
use super::profile::{self, ApiKey, LaunchSpec, ModelProfile, ServerDirs};

#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    pub startup_timeout: Duration,
    pub stop_timeout: Duration,
    pub poll_interval: Duration,
    pub external_interval: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            startup_timeout: Duration::from_secs(300),
            stop_timeout: Duration::from_secs(10),
            poll_interval: Duration::from_millis(500),
            external_interval: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StartRequest {
    pub install_root: PathBuf,
    pub profile: ModelProfile,
    /// Working, temporary and GPU cache folders of the server, all inside
    /// the application data folder.
    pub dirs: ServerDirs,
    pub logs_dir: Option<PathBuf>,
    pub acknowledge_warnings: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StartPhase {
    Preflight,
    Loading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FailureCode {
    InstallInvalid,
    ProbeFailed,
    UnsupportedBuild,
    PreflightBlocked,
    PreflightWarnings,
    SpawnFailed,
    StartupExited,
    StartupTimeout,
    PortTakenByForeign,
    PortCheckFailed,
    AuthNotEnforced,
    IdentityMismatch,
    ProcessExited,
    TerminationUnconfirmed,
    Cancelled,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: FailureCode,
    pub message: String,
}

impl Failure {
    fn new(code: FailureCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Results of checks against the real server after it reported ready.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityChecks {
    /// `/props` without the key was refused.
    pub auth_enforced: bool,
    /// A request with a foreign `Origin` got no matching CORS header.
    pub cors_restricted: bool,
    /// `model_path` from `/props` matched the profile; `None` if not reported.
    pub model_path_matches: Option<bool>,
    /// Context size reported by the server, if any.
    pub ctx_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RuntimeState {
    Stopped,
    Starting {
        phase: StartPhase,
        profile_id: String,
        port: u16,
        pid: Option<u32>,
    },
    Ready {
        profile_id: String,
        port: u16,
        pid: u32,
        checks: SecurityChecks,
    },
    Stopping {
        pid: Option<u32>,
    },
    Failed {
        code: FailureCode,
        message: String,
        /// An owned process still exists; a new start is refused until its
        /// termination is confirmed.
        process_alive: bool,
    },
    External {
        port: u16,
        healthy: Option<bool>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSnapshot {
    pub seq: u64,
    pub generation: u64,
    pub state: RuntimeState,
    pub preflight: Option<PreflightReport>,
    pub build: Option<BuildInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("Модель уже запускается или работает")]
    AlreadyRunning,
    #[error("Модель останавливается, дождитесь завершения")]
    Busy,
    #[error("Предыдущий процесс сервера ещё не завершился")]
    PreviousProcessRunning,
    #[error("Подключён внешний сервер, сначала отключитесь от него")]
    ExternalConnected,
    #[error("Внешний сервер не подключён")]
    NotExternal,
    #[error("Приложение завершает работу")]
    ShuttingDown,
    #[error("Управление сервером недоступно")]
    Unavailable,
}

pub type EmitFn = Arc<dyn Fn(RuntimeSnapshot) + Send + Sync>;
type Reply = oneshot::Sender<Result<RuntimeSnapshot, CommandError>>;

enum Command {
    Start(Box<StartRequest>, Reply),
    Stop(Reply),
    Connect(u16, Reply),
    Disconnect(Reply),
    Shutdown(oneshot::Sender<()>),
    Snapshot(oneshot::Sender<RuntimeSnapshot>),
    Endpoint(oneshot::Sender<Option<Endpoint>>),
}

/// How to reach the server of the current generation for chat requests.
/// Lives only in Rust: the key never reaches the WebView or logs.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub generation: u64,
    pub port: u16,
    /// `None` for an external server (we do not know its key).
    pub api_key: Option<Arc<ApiKey>>,
    /// Managed server: profile the model was started with.
    pub profile_id: Option<String>,
    /// Context size reported by `/props` at readiness (managed server only).
    pub ctx_size: Option<u64>,
    /// Commit of the managed build from its `--version` (`None` for an
    /// external server: its build is not ours to vouch for).
    pub build_commit: Option<String>,
}

/// Cloneable handle to the supervisor actor.
#[derive(Clone)]
pub struct Supervisor {
    commands: mpsc::Sender<Command>,
    tail: Arc<LogTail>,
    active: watch::Receiver<Option<u64>>,
}

impl Supervisor {
    /// Starts the actor on the Tauri async runtime. `emit` receives every
    /// state change.
    pub fn spawn(config: SupervisorConfig, emit: EmitFn) -> Result<Self, String> {
        let http = LocalHttp::new().map_err(|e| format!("Не удалось создать HTTP-клиент: {e}"))?;
        let (commands, command_rx) = mpsc::channel(32);
        let (events, event_rx) = mpsc::unbounded_channel();
        let tail = Arc::new(LogTail::default());
        let (active_tx, active) = watch::channel(None);
        let actor = Actor {
            active: active_tx,
            config,
            emit,
            http,
            events,
            tail: Arc::clone(&tail),
            caps_cache: Arc::new(Mutex::new(None)),
            seq: 0,
            generation: 0,
            phase: Phase::Stopped,
            owned: None,
            preflight_running: false,
            cancel: None,
            task: None,
            stop_timer: 0,
            shutting_down: false,
            shutdown_waiters: Vec::new(),
            last_preflight: None,
            last_build: None,
        };
        tauri::async_runtime::spawn(actor.run(command_rx, event_rx));
        Ok(Self {
            commands,
            tail,
            active,
        })
    }

    async fn request<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, CommandError> {
        let (reply, response) = oneshot::channel();
        self.commands
            .send(make(reply))
            .await
            .map_err(|_| CommandError::Unavailable)?;
        response.await.map_err(|_| CommandError::Unavailable)
    }

    pub async fn start(&self, request: StartRequest) -> Result<RuntimeSnapshot, CommandError> {
        self.request(|reply| Command::Start(Box::new(request), reply))
            .await?
    }

    pub async fn stop(&self) -> Result<RuntimeSnapshot, CommandError> {
        self.request(Command::Stop).await?
    }

    pub async fn connect_external(&self, port: u16) -> Result<RuntimeSnapshot, CommandError> {
        self.request(|reply| Command::Connect(port, reply)).await?
    }

    pub async fn disconnect(&self) -> Result<RuntimeSnapshot, CommandError> {
        self.request(Command::Disconnect).await?
    }

    pub async fn snapshot(&self) -> Result<RuntimeSnapshot, CommandError> {
        self.request(Command::Snapshot).await
    }

    /// The server to send chat requests to, if one is ready (managed) or
    /// connected (external). Answered by the actor, so it is consistent with
    /// [`Supervisor::active_generation`].
    pub async fn endpoint(&self) -> Result<Option<Endpoint>, CommandError> {
        self.request(Command::Endpoint).await
    }

    /// Generation of the usable server, `None` when there is none. Changes
    /// (in the actor, before any reply to a later command) whenever the
    /// server stops, fails, starts again or the external one is disconnected.
    pub fn active_generation(&self) -> watch::Receiver<Option<u64>> {
        self.active.clone()
    }

    /// Stops any owned process and refuses new starts. Returns `false` if
    /// termination was not confirmed within `timeout`.
    pub async fn shutdown(&self, timeout: Duration) -> bool {
        matches!(
            tokio::time::timeout(timeout, self.request(Command::Shutdown)).await,
            Ok(Ok(()))
        )
    }

    pub fn log_tail(&self) -> Vec<String> {
        self.tail.snapshot()
    }
}

enum Event {
    Prepared {
        generation: u64,
        outcome: Box<PrepareOutcome>,
    },
    Exited {
        generation: u64,
        status: String,
    },
    ReadyChecked {
        generation: u64,
        result: Result<SecurityChecks, Failure>,
    },
    StopTimeout {
        timer: u64,
    },
    ExternalHealth {
        generation: u64,
        healthy: bool,
    },
}

enum Phase {
    Stopped,
    Preflight {
        profile_id: String,
        port: u16,
    },
    Loading {
        profile_id: String,
        port: u16,
        api_key: Arc<ApiKey>,
        build_commit: Option<String>,
    },
    Ready {
        profile_id: String,
        port: u16,
        checks: SecurityChecks,
        build_commit: Option<String>,
        /// Kept for chat requests (stage 3); dropped (and zeroized) when the
        /// phase ends. Never serialized.
        api_key: Arc<ApiKey>,
    },
    Stopping,
    Failed(Failure),
    External {
        port: u16,
        healthy: Option<bool>,
    },
}

struct Owned {
    generation: u64,
    handle: ProcessHandle,
}

type CapsCache = Arc<Mutex<Option<(Fingerprint, Capabilities)>>>;

struct Actor {
    /// See [`Supervisor::active_generation`].
    active: watch::Sender<Option<u64>>,
    config: SupervisorConfig,
    emit: EmitFn,
    http: LocalHttp,
    events: mpsc::UnboundedSender<Event>,
    tail: Arc<LogTail>,
    caps_cache: CapsCache,
    seq: u64,
    generation: u64,
    phase: Phase,
    /// Process whose exit has not been confirmed yet.
    owned: Option<Owned>,
    /// A preflight task (which may run a `--help` probe) has not finished.
    preflight_running: bool,
    cancel: Option<watch::Sender<bool>>,
    /// Readiness or external-health task of the current generation; it owns
    /// no processes and may be aborted.
    task: Option<JoinHandle<()>>,
    stop_timer: u64,
    shutting_down: bool,
    shutdown_waiters: Vec<oneshot::Sender<()>>,
    last_preflight: Option<PreflightReport>,
    last_build: Option<BuildInfo>,
}

impl Actor {
    async fn run(
        mut self,
        mut commands: mpsc::Receiver<Command>,
        mut events: mpsc::UnboundedReceiver<Event>,
    ) {
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.on_command(command),
                    None => break,
                },
                Some(event) = events.recv() => self.on_event(event),
            }
            self.notify_shutdown_if_idle();
        }
        // Every handle is gone: dropping `self` drops the process handle,
        // and its owner task terminates the tree.
    }

    fn idle(&self) -> bool {
        self.owned.is_none() && !self.preflight_running
    }

    fn notify_shutdown_if_idle(&mut self) {
        if self.shutting_down && self.idle() {
            for waiter in self.shutdown_waiters.drain(..) {
                let _ = waiter.send(());
            }
        }
    }

    fn snapshot(&self) -> RuntimeSnapshot {
        let pid = self.owned.as_ref().map(|o| o.handle.pid());
        let state = match &self.phase {
            Phase::Stopped => RuntimeState::Stopped,
            Phase::Preflight { profile_id, port } => RuntimeState::Starting {
                phase: StartPhase::Preflight,
                profile_id: profile_id.clone(),
                port: *port,
                pid: None,
            },
            Phase::Loading {
                profile_id, port, ..
            } => RuntimeState::Starting {
                phase: StartPhase::Loading,
                profile_id: profile_id.clone(),
                port: *port,
                pid,
            },
            Phase::Ready {
                profile_id,
                port,
                checks,
                ..
            } => RuntimeState::Ready {
                profile_id: profile_id.clone(),
                port: *port,
                pid: pid.unwrap_or_default(),
                checks: checks.clone(),
            },
            Phase::Stopping => RuntimeState::Stopping { pid },
            Phase::Failed(failure) => RuntimeState::Failed {
                code: failure.code,
                message: failure.message.clone(),
                process_alive: !self.idle(),
            },
            Phase::External { port, healthy } => RuntimeState::External {
                port: *port,
                healthy: *healthy,
            },
        };
        RuntimeSnapshot {
            seq: self.seq,
            generation: self.generation,
            state,
            preflight: self.last_preflight.clone(),
            build: self.last_build.clone(),
        }
    }

    fn publish(&mut self) {
        self.seq += 1;
        let active = self.endpoint().map(|e| e.generation);
        self.active.send_if_modified(|current| {
            let changed = *current != active;
            *current = active;
            changed
        });
        (self.emit)(self.snapshot());
    }

    fn endpoint(&self) -> Option<Endpoint> {
        match &self.phase {
            Phase::Ready {
                profile_id,
                port,
                checks,
                api_key,
                build_commit,
            } => Some(Endpoint {
                generation: self.generation,
                port: *port,
                api_key: Some(Arc::clone(api_key)),
                profile_id: Some(profile_id.clone()),
                ctx_size: checks.ctx_size,
                build_commit: build_commit.clone(),
            }),
            Phase::External { port, .. } => Some(Endpoint {
                generation: self.generation,
                port: *port,
                api_key: None,
                profile_id: None,
                ctx_size: None,
                build_commit: None,
            }),
            _ => None,
        }
    }

    fn abort_task(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    fn on_command(&mut self, command: Command) {
        match command {
            Command::Start(request, reply) => {
                let result = self.start(*request);
                let _ = reply.send(result);
            }
            Command::Stop(reply) => {
                let result = self.stop();
                let _ = reply.send(result);
            }
            Command::Connect(port, reply) => {
                let result = self.connect(port);
                let _ = reply.send(result);
            }
            Command::Disconnect(reply) => {
                let result = self.disconnect();
                let _ = reply.send(result);
            }
            Command::Shutdown(reply) => {
                self.shutting_down = true;
                if matches!(self.phase, Phase::External { .. }) {
                    let _ = self.disconnect();
                }
                let _ = self.stop();
                self.shutdown_waiters.push(reply);
            }
            Command::Snapshot(reply) => {
                let _ = reply.send(self.snapshot());
            }
            Command::Endpoint(reply) => {
                let _ = reply.send(self.endpoint());
            }
        }
    }

    fn check_can_begin(&self) -> Result<(), CommandError> {
        if self.shutting_down {
            return Err(CommandError::ShuttingDown);
        }
        match self.phase {
            Phase::External { .. } => return Err(CommandError::ExternalConnected),
            Phase::Preflight { .. } | Phase::Loading { .. } | Phase::Ready { .. } => {
                return Err(CommandError::AlreadyRunning);
            }
            Phase::Stopping => return Err(CommandError::Busy),
            Phase::Stopped | Phase::Failed(_) => {}
        }
        if !self.idle() {
            return Err(CommandError::PreviousProcessRunning);
        }
        Ok(())
    }

    fn start(&mut self, request: StartRequest) -> Result<RuntimeSnapshot, CommandError> {
        self.check_can_begin()?;
        self.generation += 1;
        let generation = self.generation;
        let (cancel, cancel_rx) = watch::channel(false);
        self.cancel = Some(cancel);
        self.preflight_running = true;
        self.last_preflight = None;
        self.phase = Phase::Preflight {
            profile_id: request.profile.id.clone(),
            port: request.profile.port,
        };
        let http = self.http.clone();
        let cache = Arc::clone(&self.caps_cache);
        let events = self.events.clone();
        tokio::spawn(async move {
            let outcome = prepare(request, http, cache, cancel_rx).await;
            let _ = events.send(Event::Prepared {
                generation,
                outcome: Box::new(outcome),
            });
        });
        self.publish();
        Ok(self.snapshot())
    }

    fn arm_stop_timer(&mut self) {
        self.stop_timer += 1;
        let timer = self.stop_timer;
        let events = self.events.clone();
        let timeout = self.config.stop_timeout;
        tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            let _ = events.send(Event::StopTimeout { timer });
        });
    }

    fn stop(&mut self) -> Result<RuntimeSnapshot, CommandError> {
        match self.phase {
            Phase::External { .. } => return Err(CommandError::ExternalConnected),
            Phase::Stopped => return Ok(self.snapshot()),
            _ => {}
        }
        if self.idle() {
            // Failed with nothing left running: just clear the failure.
            self.phase = Phase::Stopped;
            self.publish();
            return Ok(self.snapshot());
        }
        self.abort_task();
        if let Some(cancel) = &self.cancel {
            let _ = cancel.send(true);
        }
        if let Some(owned) = &self.owned {
            owned.handle.kill();
        }
        self.phase = Phase::Stopping;
        self.arm_stop_timer();
        self.publish();
        Ok(self.snapshot())
    }

    fn connect(&mut self, port: u16) -> Result<RuntimeSnapshot, CommandError> {
        self.check_can_begin()?;
        self.generation += 1;
        let generation = self.generation;
        self.phase = Phase::External {
            port,
            healthy: None,
        };
        let http = self.http.clone();
        let events = self.events.clone();
        let interval = self.config.external_interval;
        self.task = Some(tokio::spawn(async move {
            loop {
                // Never sends the key: this process was not started by us.
                let healthy = http.health(port).await == Health::Ready;
                if events
                    .send(Event::ExternalHealth {
                        generation,
                        healthy,
                    })
                    .is_err()
                {
                    return;
                }
                tokio::time::sleep(interval).await;
            }
        }));
        self.publish();
        Ok(self.snapshot())
    }

    fn disconnect(&mut self) -> Result<RuntimeSnapshot, CommandError> {
        if !matches!(self.phase, Phase::External { .. }) {
            return Err(CommandError::NotExternal);
        }
        self.abort_task();
        self.phase = Phase::Stopped;
        self.publish();
        Ok(self.snapshot())
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Prepared {
                generation,
                outcome,
            } => self.on_prepared(generation, *outcome),
            Event::Exited { generation, status } => self.on_exited(generation, &status),
            Event::ReadyChecked { generation, result } => {
                if generation != self.generation {
                    return;
                }
                let Phase::Loading {
                    profile_id,
                    port,
                    api_key,
                    build_commit,
                } = &self.phase
                else {
                    return;
                };
                self.phase = match result {
                    Ok(checks) => Phase::Ready {
                        profile_id: profile_id.clone(),
                        port: *port,
                        checks,
                        api_key: Arc::clone(api_key),
                        build_commit: build_commit.clone(),
                    },
                    Err(failure) => {
                        if let Some(owned) = &self.owned {
                            owned.handle.kill();
                        }
                        Phase::Failed(failure)
                    }
                };
                self.task = None;
                self.publish();
            }
            Event::StopTimeout { timer } => {
                if timer == self.stop_timer && matches!(self.phase, Phase::Stopping) && !self.idle()
                {
                    self.phase = Phase::Failed(Failure::new(
                        FailureCode::TerminationUnconfirmed,
                        format!(
                            "Завершение процесса не подтверждено за {:?}; процесс остаётся под контролем приложения, новый запуск заблокирован",
                            self.config.stop_timeout
                        ),
                    ));
                    self.publish();
                }
            }
            Event::ExternalHealth {
                generation,
                healthy,
            } => {
                if generation != self.generation {
                    return;
                }
                if let Phase::External {
                    healthy: current, ..
                } = &mut self.phase
                    && *current != Some(healthy)
                {
                    *current = Some(healthy);
                    self.publish();
                }
            }
        }
    }

    fn on_prepared(&mut self, generation: u64, outcome: PrepareOutcome) {
        if generation != self.generation {
            return;
        }
        self.preflight_running = false;
        self.cancel = None;
        if outcome.report.is_some() {
            self.last_preflight = outcome.report;
        }
        if outcome.build.is_some() {
            self.last_build = outcome.build;
        }
        match std::mem::replace(&mut self.phase, Phase::Stopped) {
            Phase::Preflight { profile_id, port } => match outcome.result {
                Ok(prepared) => self.launch(generation, *prepared, profile_id, port),
                Err(failure) => self.phase = Phase::Failed(failure),
            },
            Phase::Stopping => {
                if !self.idle() {
                    self.phase = Phase::Stopping;
                }
            }
            Phase::Failed(failure)
                if failure.code == FailureCode::TerminationUnconfirmed && self.idle() =>
            {
                // The cancelled preflight finished after the stop timeout.
                self.phase = Phase::Stopped;
            }
            other => self.phase = other,
        }
        self.publish();
    }

    fn launch(&mut self, generation: u64, prepared: Prepared, profile_id: String, port: u16) {
        self.tail.clear();
        let sink = LogSink::start(prepared.logs_dir.as_deref(), Arc::clone(&self.tail));
        let spec = &prepared.spec;
        let mut child = match process::spawn(&spec.program, &spec.args, &spec.command) {
            Ok(child) => child,
            Err(error) => {
                self.phase = Phase::Failed(Failure::new(
                    FailureCode::SpawnFailed,
                    format!("Не удалось запустить {}: {error}", spec.program.display()),
                ));
                return;
            }
        };
        if let Some(stdout) = child.stdout().take() {
            let sink = sink.clone();
            tokio::spawn(process::pump_lines(stdout, MAX_LINE_BYTES, move |line| {
                sink.line("stdout", line);
            }));
        }
        if let Some(stderr) = child.stderr().take() {
            let sink = sink.clone();
            tokio::spawn(process::pump_lines(stderr, MAX_LINE_BYTES, move |line| {
                sink.line("stderr", line);
            }));
        }
        let events = self.events.clone();
        let Some(handle) = process::own(child, move |status| {
            let _ = events.send(Event::Exited { generation, status });
        }) else {
            self.phase = Phase::Failed(Failure::new(
                FailureCode::SpawnFailed,
                "Процесс завершился до того, как приложение взяло его под контроль",
            ));
            return;
        };
        let pid = handle.pid();
        self.owned = Some(Owned { generation, handle });
        self.phase = Phase::Loading {
            profile_id,
            port,
            api_key: Arc::clone(&prepared.api_key),
            build_commit: prepared.build_commit.clone(),
        };
        let events = self.events.clone();
        let http = self.http.clone();
        let config = self.config.clone();
        self.task = Some(tokio::spawn(async move {
            let result = wait_ready(pid, &prepared, &http, &config).await;
            let _ = events.send(Event::ReadyChecked { generation, result });
        }));
    }

    fn on_exited(&mut self, generation: u64, status: &str) {
        if self.owned.as_ref().map(|o| o.generation) != Some(generation) {
            return;
        }
        self.owned = None;
        let output = self.tail.last(5).join("\n");
        let detail = if output.is_empty() {
            format!("код завершения {status}")
        } else {
            format!("код завершения {status}; последний вывод:\n{output}")
        };
        match &self.phase {
            Phase::Loading { .. } => {
                self.abort_task();
                self.phase = Phase::Failed(Failure::new(
                    FailureCode::StartupExited,
                    format!("Сервер завершился во время загрузки модели: {detail}"),
                ));
            }
            Phase::Ready { .. } => {
                self.phase = Phase::Failed(Failure::new(
                    FailureCode::ProcessExited,
                    format!("Сервер неожиданно завершился: {detail}"),
                ));
            }
            Phase::Stopping if self.idle() => self.phase = Phase::Stopped,
            Phase::Failed(failure) if failure.code == FailureCode::TerminationUnconfirmed => {
                self.phase = Phase::Stopped;
            }
            _ => {}
        }
        self.publish();
    }
}

/// Size and modification time of the executable and its implementation DLL:
/// capabilities are probed again whenever either changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprint(Vec<(PathBuf, u64, Option<SystemTime>)>);

fn fingerprint(install: &Install) -> Option<Fingerprint> {
    [&install.exe, &install.impl_dll]
        .into_iter()
        .map(|path| {
            let meta = std::fs::metadata(path).ok()?;
            Some((path.clone(), meta.len(), meta.modified().ok()))
        })
        .collect::<Option<Vec<_>>>()
        .map(Fingerprint)
}

struct Prepared {
    spec: LaunchSpec,
    api_key: Arc<ApiKey>,
    logs_dir: Option<PathBuf>,
    build_commit: Option<String>,
}

struct PrepareOutcome {
    report: Option<PreflightReport>,
    build: Option<BuildInfo>,
    result: Result<Box<Prepared>, Failure>,
}

impl PrepareOutcome {
    fn failed(failure: Failure) -> Self {
        Self {
            report: None,
            build: None,
            result: Err(failure),
        }
    }
}

fn cancelled() -> Failure {
    Failure::new(FailureCode::Cancelled, "Запуск отменён")
}

/// Re-validates the install, checks the build, the port, foreign servers and
/// memory, and builds the launch spec. Cancellation is honoured between
/// steps and kills a running probe before returning.
async fn prepare(
    request: StartRequest,
    http: LocalHttp,
    cache: CapsCache,
    mut cancel: watch::Receiver<bool>,
) -> PrepareOutcome {
    let root = request.install_root.clone();
    let install = match tokio::task::spawn_blocking(move || install::validate(&root)).await {
        Ok(Ok(install)) => install,
        Ok(Err(error)) => {
            return PrepareOutcome::failed(Failure::new(
                FailureCode::InstallInvalid,
                error.to_string(),
            ));
        }
        Err(error) => {
            return PrepareOutcome::failed(Failure::new(FailureCode::Internal, error.to_string()));
        }
    };
    if *cancel.borrow() {
        return PrepareOutcome::failed(cancelled());
    }
    let dirs = request.dirs.clone();
    let created = tokio::task::spawn_blocking(move || {
        [&dirs.work, &dirs.temp, &dirs.gpu_cache]
            .into_iter()
            .try_for_each(std::fs::create_dir_all)
    })
    .await;
    if let Ok(Err(error)) | Err(error) = created.map_err(std::io::Error::other) {
        return PrepareOutcome::failed(Failure::new(
            FailureCode::Internal,
            format!("Не удалось создать рабочие папки сервера: {error}"),
        ));
    }
    let base = profile::base_command(&install, &request.dirs, |name| std::env::var_os(name));

    let print = fingerprint(&install);
    let cached = cache.lock().ok().and_then(|guard| {
        guard
            .as_ref()
            .filter(|(key, _)| Some(key) == print.as_ref())
            .map(|(_, caps)| caps.clone())
    });
    let caps = match cached {
        Some(caps) => caps,
        None => match capabilities::probe(&install.exe, &base, &mut cancel).await {
            Ok(caps) => {
                if let (Some(print), Ok(mut guard)) = (print, cache.lock()) {
                    *guard = Some((print, caps.clone()));
                }
                caps
            }
            Err(ProbeError::Run {
                source: CaptureError::Cancelled,
                ..
            }) => return PrepareOutcome::failed(cancelled()),
            Err(error) => {
                return PrepareOutcome::failed(Failure::new(
                    FailureCode::ProbeFailed,
                    error.to_string(),
                ));
            }
        },
    };
    let build = Some(caps.build.clone());
    let missing = caps.missing(profile::REQUIRED_FLAGS.iter().copied());
    if !missing.is_empty() {
        return PrepareOutcome {
            report: None,
            build,
            result: Err(Failure::new(
                FailureCode::UnsupportedBuild,
                format!(
                    "Установленная сборка llama-server не поддерживает: {}",
                    missing.join(", ")
                ),
            )),
        };
    }

    let mut report = PreflightReport::default();
    preflight::check_system(request.profile.port, None, &http, &mut report).await;
    preflight::check_memory(install.model_bytes, &mut report).await;
    let failure = if *cancel.borrow() {
        Some(cancelled())
    } else if !report.blockers.is_empty() {
        Some(Failure::new(
            FailureCode::PreflightBlocked,
            join_messages(&report.blockers),
        ))
    } else if !report.warnings.is_empty() && !request.acknowledge_warnings {
        Some(Failure::new(
            FailureCode::PreflightWarnings,
            join_messages(&report.warnings),
        ))
    } else {
        None
    };
    if let Some(failure) = failure {
        return PrepareOutcome {
            report: Some(report),
            build,
            result: Err(failure),
        };
    }
    let api_key = match ApiKey::generate() {
        Ok(key) => key,
        Err(error) => {
            return PrepareOutcome::failed(Failure::new(
                FailureCode::Internal,
                format!("Не удалось создать ключ API: {error}"),
            ));
        }
    };
    let spec = profile::build_launch(&install, &request.profile, &api_key, base);
    PrepareOutcome {
        report: Some(report),
        build,
        result: Ok(Box::new(Prepared {
            spec,
            api_key: Arc::new(api_key),
            logs_dir: request.logs_dir,
            build_commit: caps.build.commit.clone(),
        })),
    }
}

fn join_messages(issues: &[preflight::Issue]) -> String {
    issues
        .iter()
        .map(|i| i.message.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

enum PortOwner {
    Nobody,
    Owned,
    Foreign(String),
}

async fn port_owner(port: u16, leader: ProcessIdentity) -> Result<PortOwner, String> {
    tokio::task::spawn_blocking(move || {
        let listeners = ports::listeners_on(port)?;
        if listeners.is_empty() {
            return Ok(PortOwner::Nobody);
        }
        // The leader's PID cannot be reused while we hold its process
        // handle; descendants are checked by ancestry and start time.
        let needs_tree = listeners.iter().any(|l| l.pid != leader.pid);
        let system = if needs_tree {
            ports::process_snapshot()
        } else {
            None
        };
        for listener in &listeners {
            let owned = listener.pid == leader.pid
                || system
                    .as_ref()
                    .is_some_and(|s| ports::is_owned(s, listener.pid, leader));
            if !owned {
                return Ok(PortOwner::Foreign(format!(
                    "{} (PID {})",
                    listener.name, listener.pid
                )));
            }
        }
        Ok(PortOwner::Owned)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Polls until the owned process listens on the port and reports healthy,
/// then verifies authentication, identity and CORS on the real server.
async fn wait_ready(
    pid: u32,
    prepared: &Prepared,
    http: &LocalHttp,
    config: &SupervisorConfig,
) -> Result<SecurityChecks, Failure> {
    let deadline = Instant::now() + config.startup_timeout;
    let port = prepared.spec.port;
    let timeout = || {
        Failure::new(
            FailureCode::StartupTimeout,
            format!("Сервер не стал готов за {:?}", config.startup_timeout),
        )
    };
    let leader = loop {
        if let Ok(Some(identity)) = tokio::task::spawn_blocking(move || ports::identify(pid)).await
        {
            break identity;
        }
        if Instant::now() >= deadline {
            return Err(timeout());
        }
        tokio::time::sleep(config.poll_interval).await;
    };
    loop {
        if Instant::now() >= deadline {
            return Err(timeout());
        }
        match port_owner(port, leader).await {
            Ok(PortOwner::Nobody) => {}
            Ok(PortOwner::Foreign(who)) => {
                return Err(Failure::new(
                    FailureCode::PortTakenByForeign,
                    format!(
                        "Порт {port} занят процессом, который запущен не этим приложением: {who}"
                    ),
                ));
            }
            Ok(PortOwner::Owned) => {
                if http.health(port).await == Health::Ready {
                    break;
                }
            }
            Err(error) => {
                return Err(Failure::new(FailureCode::PortCheckFailed, error));
            }
        }
        tokio::time::sleep(config.poll_interval).await;
    }
    verify_server(port, prepared, http).await
}

const FOREIGN_ORIGIN: &str = "http://example.invalid";

async fn verify_server(
    port: u16,
    prepared: &Prepared,
    http: &LocalHttp,
) -> Result<SecurityChecks, Failure> {
    let request_failed = |what: &str, error: http::HttpError| {
        Failure::new(FailureCode::AuthNotEnforced, format!("{what}: {error}"))
    };
    let anonymous = http
        .get(port, "/props", None, None, http::PROPS_MAX_BYTES)
        .await
        .map_err(|e| request_failed("Запрос GET /props без ключа не выполнен", e))?;
    if !matches!(anonymous.status, 401 | 403) {
        return Err(Failure::new(
            FailureCode::AuthNotEnforced,
            format!(
                "Сервер ответил на GET /props без ключа API со статусом {}; сервер остановлен",
                anonymous.status
            ),
        ));
    }
    let props = http
        .get(
            port,
            "/props",
            Some(&prepared.api_key),
            None,
            http::PROPS_MAX_BYTES,
        )
        .await
        .map_err(|e| request_failed("Запрос GET /props с ключом не выполнен", e))?;
    if props.status != 200 {
        return Err(Failure::new(
            FailureCode::IdentityMismatch,
            format!("Сервер отклонил ключ API (статус {})", props.status),
        ));
    }
    let json: serde_json::Value = serde_json::from_slice(&props.body).unwrap_or_default();
    let model_path_matches = json
        .get("model_path")
        .and_then(|v| v.as_str())
        .map(|reported| same_path(reported, &prepared.spec.model));
    if model_path_matches == Some(false) {
        return Err(Failure::new(
            FailureCode::IdentityMismatch,
            "Сервер сообщает другую модель, чем указана в профиле",
        ));
    }
    let ctx_size = json
        .get("default_generation_settings")
        .and_then(|s| s.get("n_ctx"))
        .or_else(|| json.get("n_ctx"))
        .and_then(serde_json::Value::as_u64);
    let cors = http
        .get(
            port,
            "/health",
            None,
            Some(FOREIGN_ORIGIN),
            http::HEALTH_MAX_BYTES,
        )
        .await
        .map_err(|e| request_failed("CORS check failed", e))?;
    let cors_restricted = !matches!(cors.allow_origin.as_deref(), Some("*" | FOREIGN_ORIGIN));
    Ok(SecurityChecks {
        auth_enforced: true,
        cors_restricted,
        model_path_matches,
        ctx_size,
    })
}

fn same_path(reported: &str, expected: &Path) -> bool {
    let expected = expected.to_string_lossy();
    if cfg!(windows) {
        let normalize = |s: &str| s.replace('/', "\\").to_lowercase();
        normalize(reported) == normalize(&expected)
    } else {
        reported == expected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_serialises_with_camel_case_tag_and_fields() {
        let state = RuntimeState::Failed {
            code: FailureCode::TerminationUnconfirmed,
            message: "m".into(),
            process_alive: true,
        };
        let json = serde_json::to_value(&state).expect("json");
        assert_eq!(
            json,
            serde_json::json!({
                "state": "failed",
                "code": "TERMINATION_UNCONFIRMED",
                "message": "m",
                "processAlive": true
            })
        );
        let starting = RuntimeState::Starting {
            phase: StartPhase::Loading,
            profile_id: "bonsai-8k".into(),
            port: 8080,
            pid: Some(1),
        };
        let json = serde_json::to_value(&starting).expect("json");
        assert_eq!(json["state"], "starting");
        assert_eq!(json["phase"], "loading");
        assert_eq!(json["profileId"], "bonsai-8k");
    }

    #[test]
    fn path_comparison_follows_platform_rules() {
        assert!(same_path("/a/b.gguf", Path::new("/a/b.gguf")));
        assert!(!same_path("/a/c.gguf", Path::new("/a/b.gguf")));
    }
}
