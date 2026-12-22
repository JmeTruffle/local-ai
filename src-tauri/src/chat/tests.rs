//! ChatService against an in-process fake llama-server that replays the SSE
//! recorded from the owner's real Bonsai (`tests/fixtures/llama-chat`), with
//! the real supervisor in external mode (managed mode and the kept key are
//! covered by `tests/runtime_supervisor.rs`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::client::ChatClient;
use super::reasoning::{self, ReasoningMode};
use super::service::{ChatEvent, ChatService, EventSink, ReasoningChoice};
use super::store::{self, Exchange, Status};
use crate::error::ErrorCode;
use crate::runtime::supervisor::{Supervisor, SupervisorConfig};
use crate::state::{AppState, StorageState};
use crate::storage::Storage;
use crate::updater::gate::MaintenanceGate;

const HISTORY_SSE: &str = include_str!("../../tests/fixtures/llama-chat/stream-history.sse");
const OVERFLOW: &str = include_str!("../../tests/fixtures/llama-chat/overflow.json");
const XHIGH_LINE: &str = "<system>Reasoning effort is set to xhigh</system>";
const EMPTY_THINK: &str = "<think></think>";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    /// All recorded chunks at once.
    Replay,
    /// Recorded chunks with a delay before each one.
    Slow(u64),
    /// A few chunks, then the connection is closed without `[DONE]`.
    Drop,
    /// HTTP 400 `exceed_context_size_error` (recorded body).
    Overflow,
    /// A few chunks, then nothing while the connection stays open.
    Hang,
}

struct Server {
    port: u16,
    mode: Arc<Mutex<Mode>>,
    /// Bodies of chat completion requests.
    requests: Arc<Mutex<Vec<serde_json::Value>>>,
    /// Requests whose client went away before the stream ended.
    disconnects: Arc<Mutex<usize>>,
    /// `/apply-template` applies `reasoning_effort` like the Bonsai
    /// template; off: an older template that ignores it.
    template_modes: Arc<AtomicBool>,
    /// `/apply-template` and `/tokenize` answer 503 (server busy).
    counting_down: Arc<AtomicBool>,
    /// The next N `/apply-template` requests with a `reasoning_effort`
    /// answer HTTP 500 (`usize::MAX`: always).
    mode_errors: Arc<AtomicUsize>,
    /// `/apply-template` without `reasoning_effort` answers HTTP 500.
    baseline_down: Arc<AtomicBool>,
    /// `/apply-template` does not exist (HTTP 404).
    template_missing: Arc<AtomicBool>,
}

fn data_lines(sse: &str) -> Vec<String> {
    sse.lines()
        .filter(|l| l.starts_with("data: "))
        .map(str::to_owned)
        .collect()
}

async fn serve() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = Server {
        port,
        mode: Arc::new(Mutex::new(Mode::Replay)),
        requests: Arc::default(),
        disconnects: Arc::default(),
        template_modes: Arc::new(AtomicBool::new(true)),
        counting_down: Arc::default(),
        mode_errors: Arc::default(),
        baseline_down: Arc::default(),
        template_missing: Arc::default(),
    };
    let (mode, requests, disconnects, template_modes, counting_down) = (
        Arc::clone(&server.mode),
        Arc::clone(&server.requests),
        Arc::clone(&server.disconnects),
        Arc::clone(&server.template_modes),
        Arc::clone(&server.counting_down),
    );
    let (mode_errors, baseline_down, template_missing) = (
        Arc::clone(&server.mode_errors),
        Arc::clone(&server.baseline_down),
        Arc::clone(&server.template_missing),
    );
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let mode = *mode.lock().expect("mode");
            let requests = Arc::clone(&requests);
            let disconnects = Arc::clone(&disconnects);
            let modes = template_modes.load(Ordering::SeqCst);
            let down = counting_down.load(Ordering::SeqCst);
            let faults = Faults {
                mode_errors: Arc::clone(&mode_errors),
                baseline_down: baseline_down.load(Ordering::SeqCst),
                template_missing: template_missing.load(Ordering::SeqCst),
            };
            tokio::spawn(handle(
                stream,
                mode,
                (modes, down, faults),
                requests,
                disconnects,
            ));
        }
    });
    server
}

struct Faults {
    mode_errors: Arc<AtomicUsize>,
    baseline_down: bool,
    template_missing: bool,
}

impl Faults {
    fn rejects(&self, body: &serde_json::Value) -> bool {
        if body.get("reasoning_effort").is_none() {
            return self.baseline_down;
        }
        self.mode_errors
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n > 0).then(|| if n == usize::MAX { n } else { n - 1 })
            })
            .is_ok()
    }
}

async fn handle(
    stream: TcpStream,
    mode: Mode,
    (template_modes, counting_down, faults): (bool, bool, Faults),
    requests: Arc<Mutex<Vec<serde_json::Value>>>,
    disconnects: Arc<Mutex<usize>>,
) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).await.is_err() {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).await.is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).await.is_err() {
        return;
    }
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let mut stream = reader.into_inner();
    let json = |status: &str, body: String| {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let reply = match path.as_str() {
        "/health" => json("200 OK", r#"{"status":"ok"}"#.into()),
        "/props" => json(
            "200 OK",
            r#"{"default_generation_settings":{"n_ctx":2048}}"#.into(),
        ),
        "/apply-template" | "/tokenize" if counting_down => json(
            "503 Service Unavailable",
            r#"{"error":{"code":503}}"#.into(),
        ),
        "/apply-template" if faults.template_missing => json("404 Not Found", "{}".into()),
        "/apply-template" if faults.rejects(&body) => json(
            "500 Internal Server Error",
            r#"{"error":{"code":500}}"#.into(),
        ),
        "/apply-template" => {
            let prompt: String = body["messages"]
                .as_array()
                .map(|m| {
                    m.iter()
                        .map(|m| format!("<{}>{}", m["role"], m["content"]))
                        .collect()
                })
                .unwrap_or_default();
            // Like the Bonsai template: xhigh adds a system line, none an
            // empty think block, medium nothing; anything else fails.
            let effort = body["reasoning_effort"].as_str().filter(|_| template_modes);
            match effort {
                None | Some("medium") => json(
                    "200 OK",
                    serde_json::json!({ "prompt": prompt }).to_string(),
                ),
                Some("xhigh") => json(
                    "200 OK",
                    serde_json::json!({ "prompt": format!("{XHIGH_LINE}{prompt}") }).to_string(),
                ),
                Some("none") => json(
                    "200 OK",
                    serde_json::json!({ "prompt": format!("{prompt}{EMPTY_THINK}") }).to_string(),
                ),
                Some(_) => json("500 Internal Server Error", "{}".into()),
            }
        }
        // One token per character: easy to check, never mistaken for real.
        "/tokenize" => {
            let count = body["content"].as_str().unwrap_or_default().chars().count();
            json(
                "200 OK",
                serde_json::json!({ "tokens": vec![1; count] }).to_string(),
            )
        }
        "/v1/chat/completions" => {
            requests.lock().expect("requests").push(body);
            if mode == Mode::Overflow {
                json(
                    "400 Bad Request",
                    OVERFLOW.lines().nth(1).unwrap_or_default().into(),
                )
            } else {
                stream_reply(&mut stream, mode, &disconnects).await;
                return;
            }
        }
        _ => json("404 Not Found", "{}".into()),
    };
    let _ = stream.write_all(reply.as_bytes()).await;
}

async fn stream_reply(stream: &mut TcpStream, mode: Mode, disconnects: &Mutex<usize>) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    if stream.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let lines = data_lines(HISTORY_SSE);
    let limit = if matches!(mode, Mode::Drop | Mode::Hang) {
        20
    } else {
        lines.len()
    };
    for line in lines.iter().take(limit) {
        if let Mode::Slow(ms) = mode {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        if stream
            .write_all(format!("{line}\n\n").as_bytes())
            .await
            .is_err()
            || stream.flush().await.is_err()
        {
            *disconnects.lock().expect("disconnects") += 1;
            return;
        }
    }
    if mode == Mode::Hang {
        // Wait (bounded) until the client gives up.
        let mut byte = [0u8; 1];
        let _ = tokio::time::timeout(Duration::from_secs(30), stream.read(&mut byte)).await;
        *disconnects.lock().expect("disconnects") += 1;
    }
}

struct Sink(mpsc::UnboundedSender<ChatEvent>);

impl EventSink for Sink {
    fn send(&self, event: ChatEvent) {
        let _ = self.0.send(event);
    }
}

struct Harness {
    /// `chat-generation` notices, in order: the running request id or none.
    notices: Arc<Mutex<Vec<Option<u64>>>>,
    _dir: tempfile::TempDir,
    server: Server,
    supervisor: Supervisor,
    gate: Arc<MaintenanceGate>,
    state: Arc<AppState>,
    chat: Arc<ChatService>,
}

async fn harness(connect: bool) -> Harness {
    harness_with(connect, super::client::IDLE_TIMEOUT, true).await
}

/// `trust_budget`: treat the fake (external) server like the checked build.
async fn harness_with(connect: bool, idle_timeout: Duration, trust_budget: bool) -> Harness {
    let dir = tempfile::tempdir().expect("temp");
    let state = Arc::new(AppState {
        paths: None,
        storage: StorageState::Ready(Storage::open_in(dir.path()).expect("open")),
    });
    let server = serve().await;
    let supervisor = Supervisor::spawn(
        SupervisorConfig {
            external_interval: Duration::from_millis(100),
            ..SupervisorConfig::default()
        },
        Arc::new(|_| {}),
    )
    .expect("supervisor");
    if connect {
        supervisor
            .connect_external(server.port)
            .await
            .expect("connect");
    }
    let gate = MaintenanceGate::new();
    let notices: Arc<Mutex<Vec<Option<u64>>>> = Arc::default();
    let log = Arc::clone(&notices);
    let chat = ChatService::with_client(
        Arc::clone(&state),
        Some(supervisor.clone()),
        Arc::clone(&gate),
        Arc::new(move |active| {
            log.lock()
                .expect("notices")
                .push(active.map(|a| a.request_id));
        }),
        ChatClient::new()
            .expect("client")
            .with_idle_timeout(idle_timeout),
        trust_budget,
    );
    Harness {
        notices,
        _dir: dir,
        server,
        supervisor,
        gate,
        state,
        chat,
    }
}

impl Harness {
    fn mode(&self, mode: Mode) {
        *self.server.mode.lock().expect("mode") = mode;
    }

    async fn send(
        &self,
        conversation_id: Option<i64>,
        text: &str,
    ) -> Result<(u64, mpsc::UnboundedReceiver<ChatEvent>, store::Begun), crate::error::IpcError>
    {
        self.send_in(conversation_id, text, ReasoningMode::Normal)
            .await
    }

    async fn send_in(
        &self,
        conversation_id: Option<i64>,
        text: &str,
        mode: ReasoningMode,
    ) -> Result<(u64, mpsc::UnboundedReceiver<ChatEvent>, store::Begun), crate::error::IpcError>
    {
        self.exchange(
            Exchange::Send {
                conversation_id,
                text: text.into(),
            },
            choice(mode),
        )
        .await
    }

    async fn exchange(
        &self,
        exchange: Exchange,
        choice: ReasoningChoice,
    ) -> Result<(u64, mpsc::UnboundedReceiver<ChatEvent>, store::Begun), crate::error::IpcError>
    {
        let (tx, rx) = mpsc::unbounded_channel();
        let started = self
            .chat
            .start(exchange, choice, Arc::new(Sink(tx)))
            .await?;
        Ok((started.request_id, rx, started.begun))
    }

    fn message(&self, id: i64) -> store::MessageView {
        self.state
            .storage()
            .expect("storage")
            .with_conn(|conn| Ok(store::message(conn, id)))
            .expect("conn")
            .expect("message")
    }
}

fn choice(mode: ReasoningMode) -> ReasoningChoice {
    ReasoningChoice {
        mode,
        allow_unlimited: false,
    }
}

/// All events until `Finished` (bounded wait).
async fn collect(rx: &mut mpsc::UnboundedReceiver<ChatEvent>) -> Vec<ChatEvent> {
    let mut events = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("event in time")
            .expect("channel open");
        let done = matches!(event, ChatEvent::Finished { .. });
        events.push(event);
        if done {
            return events;
        }
    }
}

fn finished(events: &[ChatEvent]) -> (Option<store::MessageView>, Option<crate::error::IpcError>) {
    match events.last() {
        Some(ChatEvent::Finished { message, error, .. }) => {
            (message.as_deref().cloned(), error.clone())
        }
        other => panic!("last event is not Finished: {other:?}"),
    }
}

fn streamed_text(events: &[ChatEvent]) -> (String, String) {
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut last_seq = 0;
    for event in events {
        if let ChatEvent::Delta {
            seq,
            content: c,
            reasoning: r,
            ..
        } = event
        {
            assert!(*seq > last_seq, "seq grows");
            last_seq = *seq;
            content.push_str(c.as_deref().unwrap_or_default());
            reasoning.push_str(r.as_deref().unwrap_or_default());
        }
    }
    (content, reasoning)
}

/// Content and reasoning of the recorded stream.
fn recorded() -> (String, String) {
    let mut content = String::new();
    let mut reasoning = String::new();
    for line in data_lines(HISTORY_SSE) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line[6..]) else {
            continue;
        };
        let delta = &value["choices"][0]["delta"];
        content.push_str(delta["content"].as_str().unwrap_or_default());
        reasoning.push_str(delta["reasoning_content"].as_str().unwrap_or_default());
    }
    (content, reasoning)
}

#[tokio::test(flavor = "multi_thread")]
async fn recorded_bonsai_stream_is_batched_stored_and_indexed() {
    let h = harness(true).await;
    let (request_id, mut rx, begun) = h.send(None, "А Италии?").await.expect("start");
    let events = collect(&mut rx).await;
    assert!(
        matches!(&events[0], ChatEvent::Started { request_id: id, .. } if *id == request_id),
        "Started comes first"
    );
    let (content, reasoning) = streamed_text(&events);
    let (expected_content, expected_reasoning) = recorded();
    assert_eq!(
        (content.as_str(), reasoning.as_str()),
        (expected_content.as_str(), expected_reasoning.as_str())
    );
    let chunks = data_lines(HISTORY_SSE).len();
    let deltas = events
        .iter()
        .filter(|e| matches!(e, ChatEvent::Delta { .. }))
        .count();
    assert!(deltas * 4 < chunks, "{deltas} batches for {chunks} chunks");

    let (message, error) = finished(&events);
    assert!(error.is_none());
    let message = message.expect("stored");
    assert_eq!(message.status, Status::Complete);
    assert_eq!(message.finish_reason.as_deref(), Some("stop"));
    assert_eq!(message.content, expected_content);
    assert_eq!(
        message.reasoning.as_deref(),
        Some(expected_reasoning.as_str())
    );
    let usage = message.usage.clone().expect("usage");
    assert_eq!((usage.prompt_tokens, usage.completion_tokens), (82, 88));
    assert!(
        message
            .decode_tps
            .is_some_and(|tps| (tps - 2.735).abs() < 0.01)
    );
    assert_eq!(message.ctx_size, Some(2048));
    assert!(
        message
            .model_label
            .as_deref()
            .is_some_and(|l| l.contains("Внешний сервер"))
    );
    assert_eq!(h.message(begun.assistant_message.id), message);

    // The request carried only role/content, without reasoning or options
    // that would override the server's sampling settings.
    let request = h.server.requests.lock().expect("requests")[0].clone();
    assert_eq!(
        request["messages"],
        serde_json::json!([{ "role": "user", "content": "А Италии?" }])
    );
    assert_eq!(request["stream"], true);
    assert_eq!(request["stream_options"]["include_usage"], true);
    assert!(request.get("temperature").is_none());

    // The slot is free again and the next message continues the branch.
    assert!(h.chat.active().is_none());
    let (_, mut rx, next) = h
        .send(Some(begun.conversation.id), "Спасибо")
        .await
        .expect("second");
    collect(&mut rx).await;
    assert_eq!(next.user_message.expect("user").parent_id, Some(message.id));
    let history = h.server.requests.lock().expect("requests")[1]["messages"].clone();
    assert_eq!(history.as_array().map(Vec::len), Some(3));
    assert_eq!(history[1]["content"], serde_json::json!(expected_content));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_before_the_first_token_stores_an_empty_cancelled_reply() {
    let h = harness(true).await;
    h.mode(Mode::Slow(500));
    let (request_id, mut rx, begun) = h.send(None, "q").await.expect("start");
    h.chat.cancel(request_id);
    h.chat.cancel(request_id); // idempotent
    let events = collect(&mut rx).await;
    let (message, error) = finished(&events);
    assert!(error.is_none());
    let message = message.expect("stored");
    assert_eq!(
        (message.status, message.content.as_str()),
        (Status::Cancelled, "")
    );
    assert!(
        !message.in_context,
        "an empty reply is not sent to the model"
    );
    assert_eq!(
        h.message(begun.assistant_message.id).status,
        Status::Cancelled
    );
    assert!(h.chat.active().is_none());
    assert_eq!(h.gate.active_tasks(), 0, "the update gate is released");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_mid_stream_keeps_partial_text_closes_connection_and_blocks_branch_changes() {
    let h = harness(true).await;
    h.mode(Mode::Slow(30));
    let (request_id, mut rx, begun) = h.send(None, "q").await.expect("start");
    let conversation = begun.conversation.id;
    // Wait for streamed text.
    loop {
        match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
            Ok(Some(ChatEvent::Delta { .. })) => break,
            Ok(Some(_)) => {}
            other => panic!("no delta: {other:?}"),
        }
    }
    // One generation at a time; its branch can't change, rename is fine.
    let busy = h.send(None, "second").await.expect_err("busy");
    assert_eq!(busy.code, ErrorCode::GenerationBusy);
    assert_eq!(
        h.chat.delete(conversation).await.expect_err("active").code,
        ErrorCode::GenerationActive
    );
    assert_eq!(
        h.chat
            .select_version(begun.user_message.as_ref().expect("user").id)
            .await
            .expect_err("active")
            .code,
        ErrorCode::GenerationActive
    );
    h.chat
        .rename(conversation, "Новое имя".into())
        .await
        .expect("rename allowed");
    assert_eq!(
        h.gate
            .enter_maintenance()
            .expect_err("generation holds the gate"),
        crate::updater::gate::Refusal::ActiveTasks(1)
    );

    h.chat.cancel(request_id);
    let events = collect(&mut rx).await;
    let message = finished(&events).0.expect("stored");
    assert_eq!(message.status, Status::Cancelled);
    assert!(!message.content.is_empty() || message.reasoning.is_some());
    // The server saw the client go away (it stops the slot on that).
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(*h.server.disconnects.lock().expect("disconnects"), 1);
    h.chat
        .delete(conversation)
        .await
        .expect("delete after the end");
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnecting_the_server_interrupts_the_stream_and_keeps_the_text() {
    let h = harness(true).await;
    h.mode(Mode::Slow(30));
    let (_, mut rx, _) = h.send(None, "q").await.expect("start");
    loop {
        if let Ok(Some(ChatEvent::Delta { .. })) =
            tokio::time::timeout(Duration::from_secs(10), rx.recv()).await
        {
            break;
        }
    }
    h.supervisor.disconnect().await.expect("disconnect");
    let events = collect(&mut rx).await;
    let (message, error) = finished(&events);
    assert_eq!(error.expect("error").code, ErrorCode::RuntimeStopped);
    let message = message.expect("stored");
    assert_eq!(message.status, Status::Interrupted);
    assert_eq!(message.error_code.as_deref(), Some("RUNTIME_STOPPED"));
    let not_ready = h.send(None, "again").await.expect_err("no server");
    assert_eq!(not_ready.code, ErrorCode::RuntimeNotReady);
    assert!(h.chat.active().is_none(), "a refused start frees the slot");
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_connection_and_context_overflow_are_reported_and_stored() {
    let h = harness(true).await;
    h.mode(Mode::Drop);
    let (_, mut rx, _) = h.send(None, "q").await.expect("start");
    let (message, error) = finished(&collect(&mut rx).await);
    assert_eq!(error.expect("error").code, ErrorCode::ConnectionLost);
    let message = message.expect("stored");
    assert_eq!(message.status, Status::Error);
    assert!(!message.in_context);

    h.mode(Mode::Overflow);
    let (_, mut rx, _) = h.send(None, "q").await.expect("start");
    let (message, error) = finished(&collect(&mut rx).await);
    let error = error.expect("error");
    assert_eq!(error.code, ErrorCode::ContextExceeded);
    assert!(error.message.contains("4149") && error.message.contains("2048"));
    assert_eq!(
        message.expect("stored").error_code.as_deref(),
        Some("CONTEXT_EXCEEDED")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_server_or_update_in_progress_refuses_before_anything_is_stored() {
    let h = harness(false).await;
    assert_eq!(
        h.send(None, "q").await.expect_err("not ready").code,
        ErrorCode::RuntimeNotReady
    );
    h.supervisor
        .connect_external(h.server.port)
        .await
        .expect("connect");
    let maintenance = h.gate.enter_maintenance().expect("maintenance");
    assert_eq!(
        h.send(None, "q").await.expect_err("update").code,
        ErrorCode::UpdateInProgress
    );
    drop(maintenance);
    assert_eq!(
        h.send(None, "   ").await.expect_err("empty").code,
        ErrorCode::InvalidArgument
    );
    let page = h.chat.list(None, 10).await.expect("list");
    assert!(page.items.is_empty(), "nothing was stored");
    let (_, mut rx, _) = h.send(None, "q").await.expect("works now");
    collect(&mut rx).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_cancels_and_waits_for_the_final_write() {
    let h = harness(true).await;
    h.mode(Mode::Slow(200));
    let (_, mut rx, begun) = h.send(None, "q").await.expect("start");
    assert!(h.chat.shutdown(Duration::from_secs(3)).await);
    assert_eq!(
        h.message(begun.assistant_message.id).status,
        Status::Cancelled
    );
    assert!(matches!(
        collect(&mut rx).await.last(),
        Some(ChatEvent::Finished { .. })
    ));
}

/// Prompt as the fake `/apply-template` builds it (one token per character).
fn fake_prompt(messages: &[(&str, &str)]) -> i64 {
    messages
        .iter()
        .map(|(role, content)| format!("<\"{role}\">{}", serde_json::json!(content)))
        .collect::<String>()
        .chars()
        .count() as i64
}

#[tokio::test(flavor = "multi_thread")]
async fn context_counts_the_exact_next_request_and_follows_the_branch() {
    let h = harness(true).await;
    let empty = h
        .chat
        .context(None, "привет".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(
        (empty.limit, empty.prompt),
        (Some(2048), Some(fake_prompt(&[("user", "привет")]))),
        "the draft is counted inside the templated request, not separately"
    );
    assert_eq!(
        h.chat
            .context(None, "  ".into(), ReasoningMode::Normal)
            .await
            .expect("ctx")
            .prompt,
        Some(0)
    );

    // While the reply streams it is not in the context; once finished it is,
    // although its message id stays the same (stale cache regression).
    h.mode(Mode::Slow(20));
    let (_, mut rx, begun) = h.send(None, "q").await.expect("start");
    let conversation = Some(begun.conversation.id);
    loop {
        if let Ok(Some(ChatEvent::Delta { .. })) =
            tokio::time::timeout(Duration::from_secs(10), rx.recv()).await
        {
            break;
        }
    }
    let streaming = h
        .chat
        .context(conversation, String::new(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(streaming.prompt, Some(fake_prompt(&[("user", "q")])));
    collect(&mut rx).await;
    let (content, _) = recorded();
    let finished = h
        .chat
        .context(conversation, String::new(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(
        finished.prompt,
        Some(fake_prompt(&[("user", "q"), ("assistant", &content)]))
    );
    let with_draft = h
        .chat
        .context(conversation, "ещё".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(
        with_draft.prompt,
        Some(fake_prompt(&[
            ("user", "q"),
            ("assistant", &content),
            ("user", "ещё")
        ]))
    );

    // A failed new version replaces the reply on the branch: only the
    // question remains in the context.
    let (tx, mut rx) = mpsc::unbounded_channel();
    h.mode(Mode::Overflow);
    h.chat
        .start(
            Exchange::Regenerate {
                assistant_message_id: begun.assistant_message.id,
            },
            choice(ReasoningMode::Normal),
            Arc::new(Sink(tx)),
        )
        .await
        .expect("regenerate");
    collect(&mut rx).await;
    let after = h
        .chat
        .context(conversation, String::new(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(after.prompt, Some(fake_prompt(&[("user", "q")])));

    // Back to the first version: the count follows again.
    h.chat
        .select_version(begun.assistant_message.id)
        .await
        .expect("select");
    let back = h
        .chat
        .context(conversation, String::new(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(back.prompt, finished.prompt);

    // Without a server nothing is known, and nothing is guessed.
    h.supervisor.disconnect().await.expect("disconnect");
    let unknown = h
        .chat
        .context(conversation, "x".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!((unknown.limit, unknown.prompt), (None, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_stops_sending_times_out_despite_batching_ticks() {
    // Ticks (50 ms) and saves keep interrupting `next()`; the idle deadline
    // must still expire.
    let h = harness_with(true, Duration::from_millis(600), true).await;
    h.mode(Mode::Hang);
    let (_, mut rx, begun) = h.send(None, "q").await.expect("start");
    let started = std::time::Instant::now();
    let events = collect(&mut rx).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    let (message, error) = finished(&events);
    assert_eq!(error.expect("error").code, ErrorCode::Timeout);
    let message = message.expect("stored");
    assert_eq!(message.status, Status::Error);
    assert_eq!(message.error_code.as_deref(), Some("TIMEOUT"));
    let (partial, _) = streamed_text(&events);
    assert_eq!(
        h.message(begun.assistant_message.id).content,
        partial,
        "the text received before the server hung is kept"
    );
    assert!(message.content.len() + message.reasoning.map_or(0, |r| r.len()) > 0);
    assert!(h.chat.active().is_none(), "slot free");
    assert_eq!(h.gate.active_tasks(), 0, "update gate released");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        *h.server.disconnects.lock().expect("disconnects"),
        1,
        "the connection is closed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_one_request_never_clears_the_state_of_the_next() {
    let h = harness(true).await;
    for _ in 0..20 {
        let (first, mut rx, _) = h.send(None, "q").await.expect("start");
        collect(&mut rx).await;
        // Started right after the terminal event of the previous request.
        let (second, mut rx, _) = h.send(None, "q").await.expect("next starts at once");
        assert_eq!(
            h.chat.active().map(|a| a.request_id),
            Some(second),
            "the slot belongs to the new request"
        );
        collect(&mut rx).await;
        let notices = h.notices.lock().expect("notices").clone();
        let tail = &notices[notices.len() - 4..];
        assert_eq!(tail, [Some(first), None, Some(second), None]);
        h.notices.lock().expect("notices").clear();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_refuses_new_requests_and_cancels_a_starting_one() {
    let h = harness(true).await;
    h.mode(Mode::Slow(200));
    let chat = Arc::clone(&h.chat);
    let starting = tokio::spawn(async move {
        let (tx, rx) = mpsc::unbounded_channel();
        let started = chat
            .start(
                Exchange::Send {
                    conversation_id: None,
                    text: "q".into(),
                },
                choice(ReasoningMode::Normal),
                Arc::new(Sink(tx)),
            )
            .await;
        (started, rx)
    });
    assert!(
        h.chat.shutdown(Duration::from_secs(5)).await,
        "idle in time"
    );
    let (started, mut rx) = starting.await.expect("task");
    if let Ok(started) = started {
        // It got its slot before shutdown: cancelled, stored, released.
        let events = collect(&mut rx).await;
        let message = finished(&events).0.expect("stored");
        assert_eq!(message.status, Status::Cancelled);
        assert_eq!(
            h.message(started.begun.assistant_message.id).status,
            Status::Cancelled
        );
    }
    assert_eq!(
        h.send(None, "q").await.expect_err("closing").code,
        ErrorCode::ShuttingDown
    );
    assert!(h.chat.active().is_none());
    assert_eq!(h.gate.active_tasks(), 0);
}

fn last_request(h: &Harness) -> serde_json::Value {
    h.server
        .requests
        .lock()
        .expect("requests")
        .last()
        .cloned()
        .expect("a chat request")
}

#[tokio::test(flavor = "multi_thread")]
async fn modes_are_checked_sent_with_a_budget_and_stored_with_metrics() {
    let h = harness(true).await;
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Deep)
        .await
        .expect("ctx");
    let support = info.reasoning.expect("checked");
    assert_eq!(support.modes, ReasoningMode::ALL.to_vec());
    assert!(support.budget);
    // The count uses the mode: the xhigh line is part of the prompt.
    let deep_prompt = fake_prompt(&[("user", "q")]) + XHIGH_LINE.chars().count() as i64;
    assert_eq!(info.prompt, Some(deep_prompt));

    let (_, mut rx, begun) = h
        .send_in(None, "q", ReasoningMode::Deep)
        .await
        .expect("start");
    let (message, error) = finished(&collect(&mut rx).await);
    assert!(error.is_none());
    let message = message.expect("stored");
    let body = last_request(&h);
    let expected = reasoning::budget(2048, deep_prompt);
    assert_eq!(body["reasoning_effort"], "xhigh");
    assert_eq!(body["reasoning_budget_tokens"].as_i64(), Some(expected));
    assert_eq!(message.reasoning_mode, Some(ReasoningMode::Deep));
    assert_eq!(message.reasoning_budget, Some(expected));
    // Metrics from the recorded timings and our own clock.
    assert_eq!(message.prompt_n, Some(82));
    assert_eq!(message.prompt_ms, Some(25_493));
    assert!(
        message
            .prompt_tps
            .is_some_and(|v| (v - 3.2165).abs() < 0.001)
    );
    assert!(message.ttft_ms.is_some());
    assert!(message.answer_ms >= message.ttft_ms);
    assert_eq!((message.draft_n, message.draft_accepted), (None, None));
    let conversation = begun.conversation.id;
    let summary = h
        .chat
        .open(conversation, None)
        .await
        .expect("open")
        .conversation;
    assert_eq!(summary.reasoning_mode, Some(ReasoningMode::Deep));

    // «Быстрый»: no reasoning, so no budget.
    let (_, mut rx, _) = h
        .send_in(Some(conversation), "ещё", ReasoningMode::Fast)
        .await
        .expect("start");
    let (message, _) = finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert_eq!(body["reasoning_effort"], "none");
    assert!(body.get("reasoning_budget_tokens").is_none());
    assert_eq!(message.expect("stored").reasoning_budget, None);

    // The choice can be changed without sending.
    let summary = h
        .chat
        .set_reasoning_mode(conversation, ReasoningMode::Normal)
        .await
        .expect("set");
    assert_eq!(summary.reasoning_mode, Some(ReasoningMode::Normal));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_template_without_modes_gets_requests_as_before() {
    // Not the checked build: there the same answer refuses (test below).
    let h = harness_with(true, super::client::IDLE_TIMEOUT, false).await;
    h.server.template_modes.store(false, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Deep)
        .await
        .expect("ctx");
    assert_eq!(
        info.reasoning.expect("checked").modes,
        Vec::new(),
        "no switcher"
    );
    assert_eq!(info.prompt, Some(fake_prompt(&[("user", "q")])));
    let (_, mut rx, begun) = h
        .send_in(None, "q", ReasoningMode::Deep)
        .await
        .expect("start");
    let (message, _) = finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert!(body.get("reasoning_effort").is_none());
    assert!(body.get("reasoning_budget_tokens").is_none());
    assert_eq!(message.expect("stored").reasoning_mode, None);
    // The chat still remembers what was chosen.
    assert_eq!(begun.conversation.reasoning_mode, Some(ReasoningMode::Deep));
}

/// Prompt of a request as the fake server counts it.
fn sent_prompt(body: &serde_json::Value, mode: ReasoningMode) -> i64 {
    let messages: Vec<(String, String)> = body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| {
            (
                m["role"].as_str().expect("role").to_owned(),
                m["content"].as_str().expect("content").to_owned(),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = messages
        .iter()
        .map(|(r, c)| (r.as_str(), c.as_str()))
        .collect();
    let line = if mode == ReasoningMode::Deep {
        XHIGH_LINE.chars().count() as i64
    } else {
        0
    };
    fake_prompt(&refs) + line
}

/// The budget is sized from the exact request that goes out, for a new
/// message, a regeneration and an edit alike.
#[tokio::test(flavor = "multi_thread")]
async fn the_budget_is_sized_from_the_request_that_is_sent() {
    let h = harness(true).await;
    let (_, mut rx, _) = h
        .send_in(None, "первый", ReasoningMode::Normal)
        .await
        .expect("send");
    let (first, _) = finished(&collect(&mut rx).await);
    let first = first.expect("stored");
    let body = last_request(&h);
    assert_eq!(
        body["reasoning_budget_tokens"].as_i64(),
        Some(reasoning::budget(
            2048,
            sent_prompt(&body, ReasoningMode::Normal)
        ))
    );

    let (_, mut rx, _) = h
        .exchange(
            Exchange::Regenerate {
                assistant_message_id: first.id,
            },
            choice(ReasoningMode::Deep),
        )
        .await
        .expect("regenerate");
    finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert_eq!(
        body["reasoning_budget_tokens"].as_i64(),
        Some(reasoning::budget(
            2048,
            sent_prompt(&body, ReasoningMode::Deep)
        ))
    );

    let user_id = first.parent_id.expect("user message");
    let (_, mut rx, _) = h
        .exchange(
            Exchange::Edit {
                user_message_id: user_id,
                text: "другой, более длинный вопрос".into(),
            },
            choice(ReasoningMode::Normal),
        )
        .await
        .expect("edit");
    finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        body["reasoning_budget_tokens"].as_i64(),
        Some(reasoning::budget(
            2048,
            sent_prompt(&body, ReasoningMode::Normal)
        ))
    );
}

fn conversations(h: &Harness) -> i64 {
    h.state
        .storage()
        .expect("storage")
        .with_conn(|conn| {
            Ok(
                conn.query_row("SELECT count(*) FROM conversations", [], |r| {
                    r.get::<_, i64>(0)
                }),
            )
        })
        .expect("conn")
        .expect("count")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_check_or_count_refuses_instead_of_reasoning_without_a_limit() {
    let h = harness(true).await;
    h.server.counting_down.store(true, Ordering::SeqCst);
    // The capability check cannot run: unknown, not "no modes".
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning, None);
    let err = h
        .send_in(None, "q", ReasoningMode::Normal)
        .await
        .expect_err("refused");
    assert_eq!(err.code, ErrorCode::ReasoningCheckFailed);
    assert_eq!(conversations(&h), 0, "nothing stored");
    assert!(
        h.server.requests.lock().expect("requests").is_empty(),
        "nothing sent"
    );

    // The check passes, but the prompt cannot be counted: still refused,
    // never sized as an empty prompt.
    h.server.counting_down.store(false, Ordering::SeqCst);
    h.chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    h.server.counting_down.store(true, Ordering::SeqCst);
    let err = h
        .send_in(None, "новый вопрос", ReasoningMode::Deep)
        .await
        .expect_err("refused");
    assert_eq!(err.code, ErrorCode::ReasoningCheckFailed);
    assert_eq!(conversations(&h), 0);
    // «Быстрый» needs no count.
    let (_, mut rx, _) = h
        .send_in(None, "q", ReasoningMode::Fast)
        .await
        .expect("fast");
    let (_, error) = finished(&collect(&mut rx).await);
    assert!(error.is_none());
    assert_eq!(last_request(&h)["reasoning_effort"], "none");

    // Back up: the failed check was not cached as "unsupported".
    h.server.counting_down.store(false, Ordering::SeqCst);
    let (_, mut rx, _) = h
        .send_in(None, "q", ReasoningMode::Normal)
        .await
        .expect("send");
    finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert_eq!(body["reasoning_effort"], "medium");
    assert!(body["reasoning_budget_tokens"].as_i64().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_first_check_is_not_cached_as_no_modes() {
    let h = harness(true).await;
    h.server.counting_down.store(true, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning, None);
    h.server.counting_down.store(false, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(
        info.reasoning.expect("checked").modes,
        ReasoningMode::ALL.to_vec()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_trusted_budget_short_room_needs_consent() {
    let h = harness_with(true, super::client::IDLE_TIMEOUT, false).await;
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Deep)
        .await
        .expect("ctx");
    let support = info.reasoning.expect("checked");
    assert_eq!(support.modes, ReasoningMode::ALL.to_vec());
    assert!(!support.budget, "external server: budget not trusted");
    // n_ctx 2048 < 2048 + 6144: not without consent, and nothing is stored.
    let err = h
        .send_in(None, "q", ReasoningMode::Deep)
        .await
        .expect_err("consent");
    assert_eq!(err.code, ErrorCode::ReasoningLimitUnsupported);
    assert_eq!(conversations(&h), 0);
    // With consent: the mode goes, no budget is claimed.
    let (_, mut rx, _) = h
        .exchange(
            Exchange::Send {
                conversation_id: None,
                text: "q".into(),
            },
            ReasoningChoice {
                mode: ReasoningMode::Deep,
                allow_unlimited: true,
            },
        )
        .await
        .expect("consented");
    let (message, _) = finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert_eq!(body["reasoning_effort"], "xhigh");
    assert!(body.get("reasoning_budget_tokens").is_none());
    assert_eq!(message.expect("stored").reasoning_budget, None);
    // «Быстрый» does not reason: no consent needed.
    let (_, mut rx, _) = h
        .send_in(None, "q", ReasoningMode::Fast)
        .await
        .expect("fast");
    finished(&collect(&mut rx).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_checked_build_a_rejected_mode_is_a_failure_not_no_modes() {
    let h = harness(true).await;
    h.server.mode_errors.store(usize::MAX, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning, None, "unknown, not \"no modes\"");
    let err = h
        .send_in(None, "q", ReasoningMode::Normal)
        .await
        .expect_err("refused");
    assert_eq!(err.code, ErrorCode::ReasoningCheckFailed);
    assert_eq!(conversations(&h), 0);
    assert!(
        h.server.requests.lock().expect("requests").is_empty(),
        "nothing sent without a limit"
    );
    // Not cached: once the template answers, the modes are there.
    h.server.mode_errors.store(0, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(
        info.reasoning.expect("checked").modes,
        ReasoningMode::ALL.to_vec()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn elsewhere_only_a_repeated_rejection_means_no_modes() {
    // A single HTTP 500 is retried and does not drop the modes.
    let h = harness_with(true, super::client::IDLE_TIMEOUT, false).await;
    h.server.mode_errors.store(1, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Fast)
        .await
        .expect("ctx");
    assert_eq!(
        info.reasoning.expect("checked").modes,
        ReasoningMode::ALL.to_vec()
    );

    // A template that rejects the values every time, while it works without
    // them: a confirmed incompatibility, requests go without a mode.
    let h = harness_with(true, super::client::IDLE_TIMEOUT, false).await;
    h.server.mode_errors.store(usize::MAX, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Deep)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning.expect("checked").modes, Vec::new());
    let (_, mut rx, _) = h
        .send_in(None, "q", ReasoningMode::Deep)
        .await
        .expect("send");
    finished(&collect(&mut rx).await);
    let body = last_request(&h);
    assert!(body.get("reasoning_effort").is_none());
    assert!(body.get("reasoning_budget_tokens").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_template_that_fails_even_without_a_mode_is_a_failure() {
    let h = harness_with(true, super::client::IDLE_TIMEOUT, false).await;
    h.server.baseline_down.store(true, Ordering::SeqCst);
    h.server.mode_errors.store(usize::MAX, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning, None);
    let err = h
        .send_in(None, "q", ReasoningMode::Normal)
        .await
        .expect_err("refused");
    assert_eq!(err.code, ErrorCode::ReasoningCheckFailed);
    assert_eq!(conversations(&h), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_the_checked_build_no_modes_never_sends_without_a_limit() {
    // Identical prompts: the modes change nothing.
    let h = harness(true).await;
    h.server.template_modes.store(false, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning, None);
    let err = h
        .send_in(None, "q", ReasoningMode::Normal)
        .await
        .expect_err("refused");
    assert_eq!(err.code, ErrorCode::ReasoningCheckFailed);
    assert_eq!(conversations(&h), 0);
    assert!(h.server.requests.lock().expect("requests").is_empty());

    // No `/apply-template` at all (404).
    let h = harness(true).await;
    h.server.template_missing.store(true, Ordering::SeqCst);
    let err = h
        .send_in(None, "q", ReasoningMode::Deep)
        .await
        .expect_err("refused");
    assert_eq!(err.code, ErrorCode::ReasoningCheckFailed);
    assert_eq!(conversations(&h), 0);
    assert!(h.server.requests.lock().expect("requests").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn elsewhere_a_missing_template_endpoint_means_no_modes() {
    let h = harness_with(true, super::client::IDLE_TIMEOUT, false).await;
    h.server.template_missing.store(true, Ordering::SeqCst);
    let info = h
        .chat
        .context(None, "q".into(), ReasoningMode::Normal)
        .await
        .expect("ctx");
    assert_eq!(info.reasoning.expect("checked").modes, Vec::new());
}
