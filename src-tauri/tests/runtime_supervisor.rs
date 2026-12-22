//! Integration tests of the runtime supervisor against the test-only fake
//! llama-server (`--features fake-server`). They run real processes, ports
//! and HTTP, so they are serialised.

#![cfg(feature = "fake-server")]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use local_ai_lib::runtime::ports;
use local_ai_lib::runtime::preflight::IssueCode;
use local_ai_lib::runtime::profile::{CacheType, ModelProfile, ServerDirs};
use local_ai_lib::runtime::supervisor::{
    CommandError, FailureCode, RuntimeSnapshot, RuntimeState, StartPhase, StartRequest, Supervisor,
    SupervisorConfig,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};
use tokio::sync::mpsc;

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const FAKE: &str = env!("CARGO_BIN_EXE_fake-llama-server");

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    work_dir: PathBuf,
    logs_dir: PathBuf,
    port: u16,
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// Minimal GGUF v3 header carrying only `general.architecture`.
fn gguf(arch: &str) -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&0_u64.to_le_bytes());
    out.extend_from_slice(&1_u64.to_le_bytes());
    let key = "general.architecture";
    out.extend_from_slice(&(key.len() as u64).to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(&8_u32.to_le_bytes());
    out.extend_from_slice(&(arch.len() as u64).to_le_bytes());
    out.extend_from_slice(arch.as_bytes());
    out
}

fn fixture(behavior: &str) -> Fixture {
    let dir = tempfile::tempdir().expect("tmp");
    let root = dir.path().join("Bonsai demo Модели");
    let cuda = root.join("bin").join("cuda");
    let models = root.join("models").join("bonsai25-gguf").join("27B");
    std::fs::create_dir_all(&cuda).expect("cuda");
    std::fs::create_dir_all(&models).expect("models");
    std::fs::copy(FAKE, cuda.join("llama-server.exe")).expect("copy fake");
    std::fs::write(cuda.join("llama-server-impl.dll"), b"dll").expect("dll");
    std::fs::write(cuda.join("fake-behavior.txt"), behavior).expect("behavior");
    // Same names as the owner's real install.
    std::fs::write(
        models.join("Ternary-Bonsai-2.5-27B-PTQ1_0-mtp.gguf"),
        gguf("qwen35"),
    )
    .expect("model");
    std::fs::write(
        models.join("Ternary-Bonsai-2.5-27B-mmproj-Q8_0.gguf"),
        gguf("clip"),
    )
    .expect("mmproj");
    let work_dir = dir.path().join("data");
    std::fs::create_dir_all(&work_dir).expect("work dir");
    let logs_dir = work_dir.join("logs");
    Fixture {
        root,
        work_dir,
        logs_dir,
        port: free_port(),
        _dir: dir,
    }
}

fn request(fx: &Fixture) -> StartRequest {
    StartRequest {
        install_root: fx.root.clone(),
        profile: ModelProfile {
            id: "bonsai-8k".into(),
            name: "Bonsai 8K".into(),
            ctx_size: 8192,
            gpu_layers: 99,
            parallel: 1,
            cache_ram_mib: 0,
            port: fx.port,
            cache_type: CacheType::F16,
        },
        dirs: ServerDirs {
            work: fx.work_dir.clone(),
            temp: fx.work_dir.join("tmp"),
            gpu_cache: fx.work_dir.join("cache").join("cuda"),
        },
        logs_dir: Some(fx.logs_dir.clone()),
        // CI machines differ in free memory; warnings are covered by unit tests.
        acknowledge_warnings: true,
    }
}

fn config() -> SupervisorConfig {
    SupervisorConfig {
        startup_timeout: Duration::from_secs(15),
        stop_timeout: Duration::from_secs(10),
        poll_interval: Duration::from_millis(50),
        external_interval: Duration::from_millis(100),
    }
}

fn supervisor(config: SupervisorConfig) -> (Supervisor, mpsc::UnboundedReceiver<RuntimeSnapshot>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let supervisor = Supervisor::spawn(
        config,
        Arc::new(move |snapshot| {
            let _ = tx.send(snapshot);
        }),
    )
    .expect("supervisor");
    (supervisor, rx)
}

async fn wait_for(
    events: &mut mpsc::UnboundedReceiver<RuntimeSnapshot>,
    what: &str,
    mut accept: impl FnMut(&RuntimeState) -> bool,
) -> RuntimeSnapshot {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last_seq = 0;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let snapshot = tokio::time::timeout(remaining, events.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
            .expect("event channel open");
        assert!(snapshot.seq > last_seq, "seq must grow");
        last_seq = snapshot.seq;
        if accept(&snapshot.state) {
            return snapshot;
        }
    }
}

fn is_ready(state: &RuntimeState) -> bool {
    matches!(state, RuntimeState::Ready { .. })
}

fn is_stopped(state: &RuntimeState) -> bool {
    matches!(state, RuntimeState::Stopped)
}

fn failed_with(code: FailureCode) -> impl FnMut(&RuntimeState) -> bool {
    move |state| matches!(state, RuntimeState::Failed { code: c, process_alive: false, .. } if *c == code)
}

fn alive(pid: u32) -> bool {
    let Ok(mut system) = System::new() else {
        return false;
    };
    let target = [Pid::from_u32(pid)];
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&target),
        true,
        ProcessRefreshKind::nothing(),
    );
    system
        .process(Pid::from_u32(pid))
        .is_some_and(|p| p.status() != ProcessStatus::Zombie)
}

async fn wait_dead(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while alive(pid) {
        assert!(Instant::now() < deadline, "process {pid} still alive");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn ready_pid(snapshot: &RuntimeSnapshot) -> u32 {
    match &snapshot.state {
        RuntimeState::Ready { pid, .. } => *pid,
        other => panic!("not ready: {other:?}"),
    }
}

fn port_free(port: u16) -> bool {
    ports::listeners_on(port).expect("listeners").is_empty()
}

#[tokio::test(flavor = "multi_thread")]
async fn start_reaches_ready_with_verified_server_and_stop_confirms_exit() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=300\n");
    let (sup, mut events) = supervisor(config());
    let started = sup.start(request(&fx)).await.expect("start");
    assert!(matches!(
        started.state,
        RuntimeState::Starting {
            phase: StartPhase::Preflight,
            ..
        }
    ));
    wait_for(&mut events, "loading", |s| {
        matches!(
            s,
            RuntimeState::Starting {
                phase: StartPhase::Loading,
                pid: Some(_),
                ..
            }
        )
    })
    .await;
    let ready = wait_for(&mut events, "ready", is_ready).await;
    let RuntimeState::Ready { checks, port, .. } = &ready.state else {
        unreachable!()
    };
    assert_eq!(*port, fx.port);
    assert!(checks.auth_enforced);
    assert!(checks.cors_restricted);
    assert_eq!(checks.model_path_matches, Some(true));
    assert_eq!(checks.ctx_size, Some(8192));
    assert!(ready.build.as_ref().is_some_and(|b| b.build == Some(12368)));
    let pid = ready_pid(&ready);

    // Chat gets the endpoint of this generation, with the kept key.
    let active = sup.active_generation();
    let endpoint = sup.endpoint().await.expect("endpoint").expect("ready");
    assert_eq!(*active.borrow(), Some(endpoint.generation));
    assert_eq!(endpoint.generation, ready.generation);
    assert_eq!(endpoint.port, fx.port);
    assert_eq!(endpoint.ctx_size, Some(8192));
    assert_eq!(endpoint.profile_id.as_deref(), Some("bonsai-8k"));
    assert!(endpoint.api_key.is_some());
    // The build started, from its own `--version` (reasoning budget trust).
    assert_eq!(endpoint.build_commit.as_deref(), Some("cefef7c9d"));

    let tail = sup.log_tail();
    assert!(
        tail.iter()
            .any(|l| l.contains("fake llama-server: loading model")),
        "{tail:?}"
    );

    sup.stop().await.expect("stop");
    // The subscription changes before stop() returns, so a stream started
    // on the old endpoint sees it.
    assert_eq!(*active.borrow(), None);
    assert!(sup.endpoint().await.expect("endpoint").is_none());
    wait_for(&mut events, "stopped", is_stopped).await;
    assert!(!alive(pid));
    assert!(port_free(fx.port));
    let log = std::fs::read_to_string(fx.logs_dir.join("llama-server.log")).expect("log file");
    assert!(log.contains("[stderr] fake llama-server: loading model"));
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_and_parallel_starts_create_one_process() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=200\n");
    let (sup, mut events) = supervisor(config());
    let (a, b) = tokio::join!(sup.start(request(&fx)), sup.start(request(&fx)));
    let oks = [a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count();
    assert_eq!(oks, 1, "exactly one start accepted");
    assert!(matches!(
        a.err().or(b.err()),
        Some(CommandError::AlreadyRunning)
    ));
    let ready = wait_for(&mut events, "ready", is_ready).await;
    assert_eq!(
        sup.start(request(&fx)).await.err(),
        Some(CommandError::AlreadyRunning)
    );
    let pid = ready_pid(&ready);
    sup.stop().await.expect("stop");
    wait_for(&mut events, "stopped", is_stopped).await;
    wait_dead(pid).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_during_preflight_and_during_loading() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=600000\n");
    let (sup, mut events) = supervisor(config());

    sup.start(request(&fx)).await.expect("start");
    let stopping = sup.stop().await.expect("stop during preflight");
    assert!(matches!(
        stopping.state,
        RuntimeState::Stopping { .. } | RuntimeState::Stopped
    ));
    wait_for(&mut events, "stopped after preflight stop", is_stopped).await;
    assert!(port_free(fx.port));

    sup.start(request(&fx)).await.expect("start again");
    let loading = wait_for(&mut events, "loading", |s| {
        matches!(
            s,
            RuntimeState::Starting {
                phase: StartPhase::Loading,
                pid: Some(_),
                ..
            }
        )
    })
    .await;
    let RuntimeState::Starting { pid: Some(pid), .. } = loading.state else {
        unreachable!()
    };
    sup.stop().await.expect("stop during loading");
    wait_for(&mut events, "stopped after loading stop", is_stopped).await;
    assert!(!alive(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_timeout_fails_and_kills_the_process() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("never_listen\n");
    let mut cfg = config();
    cfg.startup_timeout = Duration::from_secs(2);
    let (sup, mut events) = supervisor(cfg);
    sup.start(request(&fx)).await.expect("start");
    let loading = wait_for(&mut events, "loading", |s| {
        matches!(s, RuntimeState::Starting { pid: Some(_), .. })
    })
    .await;
    let RuntimeState::Starting { pid: Some(pid), .. } = loading.state else {
        unreachable!()
    };
    wait_for(
        &mut events,
        "timeout",
        failed_with(FailureCode::StartupTimeout),
    )
    .await;
    assert!(!alive(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn exit_during_load_reports_last_output() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("exit_during_load\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    let failed = wait_for(&mut events, "exit", failed_with(FailureCode::StartupExited)).await;
    let RuntimeState::Failed { message, .. } = failed.state else {
        unreachable!()
    };
    assert!(message.contains("out of memory"), "{message}");
    // A failed start can be retried; Stop clears the failure.
    sup.stop().await.expect("clear");
    wait_for(&mut events, "stopped", is_stopped).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_after_ready_is_reported() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\nexit_after_ready_ms=500\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    wait_for(&mut events, "ready", is_ready).await;
    wait_for(
        &mut events,
        "crash",
        failed_with(FailureCode::ProcessExited),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn server_that_ignores_the_api_key_is_rejected_and_stopped() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\nignore_api_key\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    wait_for(
        &mut events,
        "auth failure",
        failed_with(FailureCode::AuthNotEnforced),
    )
    .await;
    assert!(port_free(fx.port));
}

#[tokio::test(flavor = "multi_thread")]
async fn server_reporting_another_model_is_rejected() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\nwrong_model\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    wait_for(
        &mut events,
        "identity failure",
        failed_with(FailureCode::IdentityMismatch),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn busy_port_blocks_start_without_spawning() {
    let _guard = SERIAL.lock().await;
    let mut fx = fixture("load_ms=100\n");
    let holder = TcpListener::bind("127.0.0.1:0").expect("bind");
    fx.port = holder.local_addr().expect("addr").port();
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    let failed = wait_for(
        &mut events,
        "blocked",
        failed_with(FailureCode::PreflightBlocked),
    )
    .await;
    let report = failed.preflight.expect("report");
    assert!(
        report
            .blockers
            .iter()
            .any(|i| i.code == IssueCode::PortBusy)
    );
    assert!(sup.log_tail().is_empty(), "nothing was started");
}

#[tokio::test(flavor = "multi_thread")]
async fn external_server_is_detected_never_gets_the_key_and_survives_disconnect() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=0\nrecord_auth\n");
    let exe = fx.root.join("bin/cuda/llama-server.exe");
    let mut external = std::process::Command::new(&exe)
        .args(["--port", &fx.port.to_string(), "--model", "external.gguf"])
        .current_dir(&fx.work_dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("external server");
    let deadline = Instant::now() + Duration::from_secs(10);
    while port_free(fx.port) {
        assert!(Instant::now() < deadline, "external server did not listen");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    let failed = wait_for(
        &mut events,
        "blocked",
        failed_with(FailureCode::PreflightBlocked),
    )
    .await;
    let report = failed.preflight.expect("report");
    assert_eq!(report.external_server_port, Some(fx.port));
    assert!(
        report
            .blockers
            .iter()
            .any(|i| i.code == IssueCode::ExternalServer)
    );
    assert!(
        report
            .blockers
            .iter()
            .any(|i| i.code == IssueCode::ForeignLlamaServer)
    );

    sup.connect_external(fx.port).await.expect("connect");
    wait_for(&mut events, "external healthy", |s| {
        matches!(
            s,
            RuntimeState::External {
                healthy: Some(true),
                ..
            }
        )
    })
    .await;
    let endpoint = sup.endpoint().await.expect("endpoint").expect("external");
    assert!(
        endpoint.api_key.is_none(),
        "chat never sends our key to an external server"
    );
    assert_eq!(
        endpoint.build_commit, None,
        "an external build is not vouched for"
    );
    assert_eq!(endpoint.port, fx.port);
    assert_eq!(
        sup.start(request(&fx)).await.err(),
        Some(CommandError::ExternalConnected)
    );
    assert_eq!(
        sup.stop().await.err(),
        Some(CommandError::ExternalConnected)
    );
    sup.disconnect().await.expect("disconnect");
    wait_for(&mut events, "stopped", is_stopped).await;
    assert!(sup.shutdown(Duration::from_secs(5)).await);

    assert!(
        external.try_wait().expect("try_wait").is_none(),
        "external server must keep running"
    );
    assert!(
        !fx.work_dir.join("auth-requests.log").exists(),
        "the API key must never be sent to a process the app did not start"
    );
    external.kill().expect("kill external");
    external.wait().expect("wait external");
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_terminates_the_whole_process_tree() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\nspawn_child\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    let ready = wait_for(&mut events, "ready", is_ready).await;
    let leader = ready_pid(&ready);
    let child: u32 = std::fs::read_to_string(fx.work_dir.join("fake-child.pid"))
        .expect("child pid")
        .trim()
        .parse()
        .expect("number");
    assert!(alive(child));
    sup.stop().await.expect("stop");
    wait_for(&mut events, "stopped", is_stopped).await;
    assert!(!alive(leader));
    wait_dead(child).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn losing_the_supervisor_kills_the_owned_process() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    let pid = ready_pid(&wait_for(&mut events, "ready", is_ready).await);
    drop(sup);
    wait_dead(pid).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !port_free(fx.port) {
        assert!(Instant::now() < deadline, "port still held");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stderr_flood_stays_bounded() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\nstderr_flood=2000\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    wait_for(&mut events, "ready", is_ready).await;
    let tail = sup.log_tail();
    assert!(tail.len() <= 500, "{}", tail.len());
    assert!(tail.iter().all(|line| line.len() <= 4096 + 64));
    sup.stop().await.expect("stop");
    wait_for(&mut events, "stopped", is_stopped).await;
    let total: u64 = std::fs::read_dir(&fx.logs_dir)
        .expect("logs")
        .flatten()
        .map(|e| e.metadata().map(|m| m.len()).unwrap_or(0))
        .sum();
    assert!(total <= 15 * 1024 * 1024 + 3 * 8192, "{total}");
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_stops_the_runtime_and_refuses_new_starts() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("load_ms=100\n");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    let pid = ready_pid(&wait_for(&mut events, "ready", is_ready).await);
    assert!(
        sup.shutdown(Duration::from_secs(15)).await,
        "termination confirmed"
    );
    assert!(!alive(pid));
    assert_eq!(
        sup.start(request(&fx)).await.err(),
        Some(CommandError::ShuttingDown)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_install_fails_before_any_process() {
    let _guard = SERIAL.lock().await;
    let fx = fixture("");
    std::fs::remove_file(fx.root.join("bin/cuda/llama-server-impl.dll")).expect("rm");
    let (sup, mut events) = supervisor(config());
    sup.start(request(&fx)).await.expect("start");
    wait_for(
        &mut events,
        "invalid",
        failed_with(FailureCode::InstallInvalid),
    )
    .await;
    assert!(Path::new(&fx.root).exists());
}

/// Acceptance criterion 5 mechanism: if the owning process is killed (Task
/// Manager), Windows closes its Job Object handle and kills the tree.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn killing_the_owner_kills_its_job_on_windows() {
    use std::io::BufRead;
    let _guard = SERIAL.lock().await;
    let mut owner = std::process::Command::new(FAKE)
        .arg("--own-sleeper")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("owner");
    let stdout = owner.stdout.take().expect("stdout");
    let mut line = String::new();
    std::io::BufReader::new(stdout)
        .read_line(&mut line)
        .expect("pid line");
    let sleeper: u32 = line.trim().parse().expect("pid");
    assert!(alive(sleeper));
    owner.kill().expect("kill owner");
    owner.wait().expect("wait owner");
    wait_dead(sleeper).await;
}
