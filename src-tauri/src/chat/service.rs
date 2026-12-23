//! `ChatService`: one generation at a time, owned by Rust (not by a page).
//!
//! Order of a request (plan, section 16), without races against stopping the
//! model or installing an update:
//! 1. reserve the single generation slot (`GENERATION_BUSY` otherwise);
//! 2. take a `TaskPass` (no update installs while it is held);
//! 3. subscribe to the supervisor's active generation, then ask the actor for
//!    the endpoint and check that the subscription still shows the same
//!    generation; any later change aborts the stream with `RUNTIME_STOPPED`;
//! 4. store the user message and an empty `streaming` reply;
//! 5. stream; deltas go to the sink in batches, the reply is saved every 2 s;
//! 6. finalize on every outcome: final write, one terminal event, release.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use super::client::{
    ChatClient, ClientError, MAX_REPLY_BYTES, Reasoning, StreamItem, Target, Timings,
};
use super::reasoning::{self, ReasoningMode};
use super::store::{
    self, Begun, ConversationId, Exchange, MessageId, MessageView, Outcome, ReplyMeta, Role,
    Status, StoreError, Usage,
};
use crate::error::{ErrorCode, IpcError};
use crate::runtime::supervisor::{Endpoint, Supervisor};
use crate::state::AppState;
use crate::storage::profiles;
use crate::updater::gate::{MaintenanceGate, TaskPass};

pub const MAX_USER_MESSAGE_BYTES: usize = 256 * 1024;
const BATCH_INTERVAL: Duration = Duration::from_millis(50);
const BATCH_BYTES: usize = 4 * 1024;
const SAVE_INTERVAL: Duration = Duration::from_secs(2);

/// Events of one request, in order; exactly one `Finished` ends it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChatEvent {
    /// Everything the command also returns: the event may arrive first.
    Started {
        request_id: u64,
        #[serde(flatten)]
        begun: Box<Begun>,
    },
    Delta {
        request_id: u64,
        seq: u64,
        content: Option<String>,
        reasoning: Option<String>,
    },
    Finished {
        request_id: u64,
        /// The reply as stored; `None` only if the final write failed.
        message: Option<Box<MessageView>>,
        error: Option<IpcError>,
    },
}

/// Where the events of one request go (a Tauri `Channel` in the app).
/// A closed sink (reloaded WebView) does not stop the generation.
pub trait EventSink: Send + Sync + 'static {
    fn send(&self, event: ChatEvent);
}

/// The running generation, for the global indicator (`chat-generation`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveGeneration {
    pub request_id: u64,
    pub conversation_id: Option<ConversationId>,
    pub assistant_message_id: Option<MessageId>,
}

pub type NoticeFn = Arc<dyn Fn(Option<ActiveGeneration>) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub request_id: u64,
    #[serde(flatten)]
    pub begun: Begun,
}

/// Context numbers for the composer. Token numbers come from the server:
/// the exact request is templated (`/apply-template`) and tokenized
/// (`/tokenize`), so `prompt` is what the server would count. `None` when
/// unavailable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextInfo {
    pub limit: Option<i64>,
    /// The prompt that sending now would make: the active branch as it is
    /// sent to the model (finished, cancelled and interrupted replies with
    /// text) plus the draft as the new user message, with the generation
    /// prompt. Without a draft, the branch alone. Counted with the mode
    /// asked for, as it would be sent.
    pub prompt: Option<i64>,
    /// What the server supports; `None` while it is unknown (no server, or
    /// the check failed and will be repeated).
    pub reasoning: Option<ReasoningSupport>,
}

/// Reasoning support of the current server (section 6.1, Р6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningSupport {
    /// Modes the template accepts; empty: no switcher, requests go without
    /// a mode, as in v0.3.0.
    pub modes: Vec<ReasoningMode>,
    /// `reasoning_budget_tokens` is trusted: a checked build of a server we
    /// started, with a known n_ctx. Otherwise a mode that reasons is
    /// unlimited and short room needs consent.
    pub budget: bool,
}

/// The reasoning part of a send request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReasoningChoice {
    pub mode: ReasoningMode,
    /// The user agreed to reason without a working limit on short room
    /// (Р6). Ignored when the budget works.
    pub allow_unlimited: bool,
}

struct Slot {
    request_id: u64,
    conversation_id: Option<ConversationId>,
    assistant_message_id: Option<MessageId>,
    cancel: watch::Sender<bool>,
}

/// The last exact count: runtime generation, mode and the messages counted.
/// Keyed by the messages themselves, so any change of the branch, of a
/// reply's text or status (streaming -> finished, cancelled, failed) or of
/// the draft is a different key; a new runtime generation (other model or
/// profile) or another mode (the template differs) too.
type PromptKey = (u64, Option<ReasoningMode>, Vec<(Role, String)>);

#[derive(Default)]
struct CountCache {
    prompt: Option<(PromptKey, i64)>,
    /// runtime generation -> n_ctx of an external server.
    external_ctx: Option<(u64, Option<i64>)>,
    /// runtime generation -> modes the template accepts. Only definite
    /// answers are kept; a failed check is repeated.
    modes: Option<(u64, Vec<ReasoningMode>)>,
}

pub struct ChatService {
    state: Arc<AppState>,
    supervisor: Option<Supervisor>,
    gate: Arc<MaintenanceGate>,
    client: ChatClient,
    notice: NoticeFn,
    next_request: AtomicU64,
    /// The running request. `idle` and the notice change only under this
    /// lock, so a request that ends can never overwrite the state of the
    /// next one.
    slot: Mutex<Option<Slot>>,
    idle: watch::Sender<bool>,
    /// Set by `shutdown`: no new requests while the app exits.
    closing: AtomicBool,
    counts: Mutex<CountCache>,
    /// Tests only: treat any server as the checked build (the fake one is
    /// external): its budget is trusted and a mode rejection is a failure.
    trust_any_budget: bool,
}

fn error(code: ErrorCode, message: impl Into<String>) -> IpcError {
    IpcError::new(code, message)
}

fn store_error(err: StoreError) -> IpcError {
    match err {
        StoreError::NotFound => error(ErrorCode::NotFound, "Диалог или сообщение не найдены"),
        StoreError::Conflict(reason) => {
            tracing::warn!(reason, "chat store conflict");
            error(
                ErrorCode::InvalidArgument,
                "Действие недоступно для этого сообщения",
            )
        }
        StoreError::Storage(err) => {
            tracing::error!(error = %err, "chat storage operation failed");
            error(ErrorCode::StorageFailure, err.to_string())
        }
    }
}

fn client_error(err: &ClientError) -> IpcError {
    match err {
        ClientError::Connection(_) | ClientError::Closed => error(
            ErrorCode::ConnectionLost,
            "Соединение с сервером модели прервано",
        ),
        ClientError::Timeout => error(
            ErrorCode::Timeout,
            "Сервер модели не отвечает больше 120 секунд",
        ),
        ClientError::TooLarge => error(
            ErrorCode::ResponseTooLarge,
            "Ответ слишком большой (лимит 2 МиБ); генерация остановлена",
        ),
        ClientError::Invalid(_) => error(
            ErrorCode::ResponseInvalid,
            "Сервер модели вернул ответ в неожиданном формате",
        ),
        ClientError::ContextExceeded {
            prompt_tokens,
            n_ctx,
        } => {
            let detail = match (prompt_tokens, n_ctx) {
                (Some(p), Some(n)) => format!(" ({p} токенов при лимите {n})"),
                _ => String::new(),
            };
            error(
                ErrorCode::ContextExceeded,
                format!(
                    "Диалог не помещается в контекст модели{detail}. Начните новый чат или выберите профиль с большим контекстом"
                ),
            )
        }
        ClientError::Unauthorized => error(
            ErrorCode::ServerError,
            "Сервер модели отклонил запрос: требуется ключ API",
        ),
        ClientError::Server { status, message } => error(
            ErrorCode::ServerError,
            if message.is_empty() {
                format!("Сервер модели вернул ошибку {status}")
            } else {
                format!("Сервер модели вернул ошибку {status}: {message}")
            },
        ),
    }
}

fn storage_unavailable() -> IpcError {
    error(
        ErrorCode::StorageUnavailable,
        "База данных недоступна; история чатов не может быть сохранена",
    )
}

/// Accumulated reply of the running request.
#[derive(Default)]
struct Reply {
    content: String,
    reasoning: String,
    finish_reason: Option<String>,
    usage: Option<Usage>,
    timings: Timings,
    /// When the request was sent; TTFT and time to answer count from here.
    sent_at: Option<Instant>,
    ttft_ms: Option<i64>,
    answer_ms: Option<i64>,
    reasoning_budget: Option<i64>,
    reasoning_started: Option<Instant>,
    reasoning_ms: Option<i64>,
    pending_content: String,
    pending_reasoning: String,
    seq: u64,
}

impl Reply {
    fn add(&mut self, content: Option<String>, reasoning: Option<String>) -> Result<(), IpcError> {
        let since_sent = || {
            self.sent_at
                .and_then(|at| i64::try_from(at.elapsed().as_millis()).ok())
        };
        if self.ttft_ms.is_none() {
            self.ttft_ms = since_sent();
        }
        if content.is_some() && self.answer_ms.is_none() {
            self.answer_ms = since_sent();
        }
        if let Some(reasoning) = reasoning {
            self.reasoning_started.get_or_insert_with(Instant::now);
            self.reasoning.push_str(&reasoning);
            self.pending_reasoning.push_str(&reasoning);
        }
        if let Some(content) = content {
            self.end_reasoning();
            self.content.push_str(&content);
            self.pending_content.push_str(&content);
        }
        if self.content.len() > MAX_REPLY_BYTES || self.reasoning.len() > MAX_REPLY_BYTES {
            return Err(client_error(&ClientError::TooLarge));
        }
        Ok(())
    }

    fn end_reasoning(&mut self) {
        if self.reasoning_ms.is_none()
            && let Some(started) = self.reasoning_started
        {
            self.reasoning_ms = i64::try_from(started.elapsed().as_millis()).ok();
        }
    }

    fn pending_len(&self) -> usize {
        self.pending_content.len() + self.pending_reasoning.len()
    }

    fn take_delta(&mut self, request_id: u64) -> Option<ChatEvent> {
        if self.pending_len() == 0 {
            return None;
        }
        self.seq += 1;
        let non_empty = |s: String| (!s.is_empty()).then_some(s);
        Some(ChatEvent::Delta {
            request_id,
            seq: self.seq,
            content: non_empty(std::mem::take(&mut self.pending_content)),
            reasoning: non_empty(std::mem::take(&mut self.pending_reasoning)),
        })
    }

    fn reasoning(&self) -> Option<String> {
        (!self.reasoning.is_empty()).then(|| self.reasoning.clone())
    }
}

/// A started request, handed to the background task.
struct Job {
    request_id: u64,
    assistant_id: MessageId,
    endpoint: Endpoint,
    mode: Option<ReasoningMode>,
    budget: Option<i64>,
    active: watch::Receiver<Option<u64>>,
    cancelled: watch::Receiver<bool>,
    sink: Arc<dyn EventSink>,
    guard: SlotGuard,
}

/// How the stream ended.
enum End {
    Completed,
    Cancelled,
    RuntimeStopped,
    Failed(IpcError),
}

/// Releases the slot and the pass even if the task unwinds.
struct SlotGuard {
    service: Arc<ChatService>,
    request_id: u64,
    _pass: TaskPass,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.service.release(self.request_id);
    }
}

impl ChatService {
    pub fn new(
        state: Arc<AppState>,
        supervisor: Option<Supervisor>,
        gate: Arc<MaintenanceGate>,
        notice: NoticeFn,
    ) -> Result<Arc<Self>, String> {
        let client =
            ChatClient::new().map_err(|e| format!("Не удалось создать HTTP-клиент чата: {e}"))?;
        Ok(Self::with_client(
            state, supervisor, gate, notice, client, false,
        ))
    }

    pub(crate) fn with_client(
        state: Arc<AppState>,
        supervisor: Option<Supervisor>,
        gate: Arc<MaintenanceGate>,
        notice: NoticeFn,
        client: ChatClient,
        trust_any_budget: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            state,
            supervisor,
            gate,
            client,
            notice,
            next_request: AtomicU64::new(1),
            slot: Mutex::new(None),
            idle: watch::channel(true).0,
            closing: AtomicBool::new(false),
            counts: Mutex::new(CountCache::default()),
            trust_any_budget,
        })
    }

    /// Frees the slot of `request_id` (and only that one) and reports idle,
    /// atomically with respect to `start`.
    fn release(&self, request_id: u64) {
        let mut slot = self.lock_slot();
        if slot.as_ref().is_some_and(|s| s.request_id == request_id) {
            *slot = None;
            self.idle.send_replace(true);
            (self.notice)(None);
        }
    }

    fn lock_slot(&self) -> MutexGuard<'_, Option<Slot>> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_counts(&self) -> MutexGuard<'_, CountCache> {
        self.counts.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn active(&self) -> Option<ActiveGeneration> {
        self.lock_slot().as_ref().map(|slot| ActiveGeneration {
            request_id: slot.request_id,
            conversation_id: slot.conversation_id,
            assistant_message_id: slot.assistant_message_id,
        })
    }

    /// Cancels the request if it is the running one. Idempotent.
    pub fn cancel(&self, request_id: u64) {
        if let Some(slot) = self.lock_slot().as_ref()
            && slot.request_id == request_id
        {
            slot.cancel.send_replace(true);
        }
    }

    /// Cancels the running generation and waits (bounded) until its final
    /// write is done. Called on exit before the supervisor shuts down.
    pub async fn shutdown(&self, timeout: Duration) -> bool {
        {
            // Under the slot lock: a `start` either reserved its slot before
            // (and is cancelled here) or sees `closing` and is refused.
            let slot = self.lock_slot();
            self.closing.store(true, Ordering::SeqCst);
            if let Some(slot) = slot.as_ref() {
                slot.cancel.send_replace(true);
            }
        }
        let mut idle = self.idle.subscribe();
        tokio::time::timeout(timeout, idle.wait_for(|idle| *idle))
            .await
            .is_ok_and(|r| r.is_ok())
    }

    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&rusqlite::Connection) -> store::StoreResult<T> + Send + 'static,
    ) -> Result<T, IpcError> {
        let state = Arc::clone(&self.state);
        tokio::task::spawn_blocking(move || {
            let storage = state.storage().ok_or_else(storage_unavailable)?;
            storage
                .with_conn(|conn| Ok(f(conn)))
                .map_err(|e| store_error(StoreError::Storage(e)))?
                .map_err(store_error)
        })
        .await
        .map_err(|_| error(ErrorCode::Internal, "Внутренняя ошибка чата"))?
    }

    /// Endpoint of the current server and a subscription that will report
    /// when it goes away. `RUNTIME_NOT_READY` if there is none.
    async fn endpoint(&self) -> Result<(Endpoint, watch::Receiver<Option<u64>>), IpcError> {
        let not_ready = || {
            error(
                ErrorCode::RuntimeNotReady,
                "Модель не запущена. Запустите её на странице «Модели»",
            )
        };
        let supervisor = self.supervisor.as_ref().ok_or_else(not_ready)?;
        let active = supervisor.active_generation();
        let endpoint = supervisor.endpoint().await?.ok_or_else(not_ready)?;
        if *active.borrow() != Some(endpoint.generation) {
            return Err(not_ready());
        }
        Ok((endpoint, active))
    }

    /// Starts a generation; events go to `sink`. Returns as soon as the
    /// request is stored; the stream continues in the background.
    pub async fn start(
        self: &Arc<Self>,
        exchange: Exchange,
        choice: ReasoningChoice,
        sink: Arc<dyn EventSink>,
    ) -> Result<Started, IpcError> {
        validate(&exchange)?;
        let request_id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (cancel, cancelled) = watch::channel(false);
        {
            let mut slot = self.lock_slot();
            if self.closing.load(Ordering::SeqCst) {
                return Err(error(ErrorCode::ShuttingDown, "Приложение закрывается"));
            }
            if slot.is_some() {
                return Err(error(
                    ErrorCode::GenerationBusy,
                    "Уже идёт генерация ответа; дождитесь её окончания или остановите",
                ));
            }
            *slot = Some(Slot {
                request_id,
                conversation_id: None,
                assistant_message_id: None,
                cancel,
            });
            self.idle.send_replace(false);
        }
        let pass = match self.gate.begin_task() {
            Ok(pass) => pass,
            Err(err) => {
                self.release(request_id);
                return Err(err);
            }
        };
        let guard = SlotGuard {
            service: Arc::clone(self),
            request_id,
            _pass: pass,
        };
        let (endpoint, active) = self.endpoint().await?;
        let ctx_size = self.ctx_size(&endpoint).await;
        let (sent_mode, budget) = self
            .plan_reasoning(&endpoint, ctx_size, &exchange, choice)
            .await?;
        let meta = ReplyMeta {
            model_label: self.model_label(&endpoint).await,
            ctx_size,
            chosen_mode: choice.mode,
            sent_mode,
        };
        let begun = self
            .blocking(move |conn| store::begin_exchange(conn, &exchange, &meta))
            .await?;
        let conversation_id = begun.conversation.id;
        let assistant_id = begun.assistant_message.id;
        {
            let mut slot = self.lock_slot();
            if let Some(slot) = slot.as_mut().filter(|s| s.request_id == request_id) {
                slot.conversation_id = Some(conversation_id);
                slot.assistant_message_id = Some(assistant_id);
                (self.notice)(Some(ActiveGeneration {
                    request_id,
                    conversation_id: Some(conversation_id),
                    assistant_message_id: Some(assistant_id),
                }));
            }
        }
        sink.send(ChatEvent::Started {
            request_id,
            begun: Box::new(begun.clone()),
        });
        let service = Arc::clone(self);
        tokio::spawn(async move {
            service
                .run(Job {
                    request_id,
                    assistant_id,
                    endpoint,
                    mode: sent_mode,
                    budget,
                    active,
                    cancelled,
                    sink,
                    guard,
                })
                .await;
        });
        Ok(Started { request_id, begun })
    }

    async fn run(self: Arc<Self>, job: Job) {
        let Job {
            request_id,
            assistant_id,
            endpoint,
            mode,
            budget,
            mut active,
            mut cancelled,
            sink,
            guard,
        } = job;
        let mut reply = Reply::default();
        let generation = endpoint.generation;
        let end = if *cancelled.borrow() {
            End::Cancelled
        } else {
            tokio::select! {
                end = self.stream(request_id, assistant_id, (&endpoint, mode, budget), &mut reply, sink.as_ref()) => end,
                _ = cancelled.wait_for(|c| *c) => End::Cancelled,
                _ = active.wait_for(|a| *a != Some(generation)) => End::RuntimeStopped,
            }
        };
        reply.end_reasoning();
        if let Some(delta) = reply.take_delta(request_id) {
            sink.send(delta);
        }
        let (status, error_code, failure) = match end {
            End::Completed => (Status::Complete, None, None),
            End::Cancelled => (Status::Cancelled, None, None),
            End::RuntimeStopped => {
                let err = error(
                    ErrorCode::RuntimeStopped,
                    "Модель остановлена во время генерации; сохранён полученный текст",
                );
                (Status::Interrupted, Some(err.code), Some(err))
            }
            End::Failed(err) => (Status::Error, Some(err.code), Some(err)),
        };
        let outcome = Outcome {
            status,
            content: std::mem::take(&mut reply.content),
            reasoning: reply.reasoning(),
            finish_reason: reply.finish_reason.take(),
            error_code: error_code.map(code_name),
            usage: reply.usage.take(),
            timings: std::mem::take(&mut reply.timings),
            reasoning_ms: reply.reasoning_ms,
            ttft_ms: reply.ttft_ms,
            answer_ms: reply.answer_ms,
            reasoning_budget: reply.reasoning_budget,
        };
        let (message, error) = match self
            .blocking(move |conn| store::finish(conn, assistant_id, &outcome))
            .await
        {
            Ok(message) => (Some(Box::new(message)), failure),
            Err(store) => (None, Some(failure.unwrap_or(store))),
        };
        // Free before the terminal event: whoever reacts to it may start
        // the next request right away.
        drop(guard);
        sink.send(ChatEvent::Finished {
            request_id,
            message,
            error,
        });
    }

    async fn stream(
        self: &Arc<Self>,
        request_id: u64,
        assistant_id: MessageId,
        (endpoint, mode, budget): (&Endpoint, Option<ReasoningMode>, Option<i64>),
        reply: &mut Reply,
        sink: &dyn EventSink,
    ) -> End {
        let history = match self
            .blocking(move |conn| store::history_for(conn, assistant_id))
            .await
        {
            Ok(history) => history,
            Err(err) => return End::Failed(err),
        };
        let target = Target {
            port: endpoint.port,
            api_key: endpoint.api_key.as_deref(),
        };
        reply.reasoning_budget = budget;
        reply.sent_at = Some(Instant::now());
        let request = Reasoning { mode, budget };
        let mut stream = match self.client.stream(target, &history, request).await {
            Ok(stream) => stream,
            Err(err) => return End::Failed(client_error(&err)),
        };
        let mut tick = tokio::time::interval(BATCH_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_save = Instant::now();
        loop {
            tokio::select! {
                item = stream.next() => match item {
                    Ok(Some(StreamItem::Delta { content, reasoning })) => {
                        if let Err(err) = reply.add(content, reasoning) {
                            return End::Failed(err);
                        }
                        if reply.pending_len() >= BATCH_BYTES
                            && let Some(delta) = reply.take_delta(request_id)
                        {
                            sink.send(delta);
                        }
                    }
                    Ok(Some(StreamItem::Finish { reason })) => reply.finish_reason = Some(reason),
                    Ok(Some(StreamItem::Usage { usage, timings })) => {
                        reply.usage = Some(usage);
                        reply.timings = timings;
                    }
                    Ok(Some(StreamItem::End) | None) => return End::Completed,
                    Err(err) => return End::Failed(client_error(&err)),
                },
                _ = tick.tick() => {
                    if let Some(delta) = reply.take_delta(request_id) {
                        sink.send(delta);
                    }
                    if last_save.elapsed() >= SAVE_INTERVAL {
                        last_save = Instant::now();
                        let content = reply.content.clone();
                        let reasoning = reply.reasoning();
                        // A failed periodic save is not fatal: the final write follows.
                        if let Err(err) = self
                            .blocking(move |conn| {
                                store::save_progress(conn, assistant_id, &content, reasoning.as_deref())
                            })
                            .await
                        {
                            tracing::warn!(code = ?err.code, "periodic reply save failed");
                        }
                    }
                }
            }
        }
    }

    async fn model_label(self: &Arc<Self>, endpoint: &Endpoint) -> String {
        let Some(profile_id) = endpoint.profile_id.clone() else {
            return format!("Внешний сервер · порт {}", endpoint.port);
        };
        let fallback = profile_id.clone();
        self.blocking(move |conn| Ok(profiles::get(conn, &profile_id)?))
            .await
            .ok()
            .flatten()
            .map_or(fallback, |profile| profile.name)
    }

    /// n_ctx: from the readiness check for a managed server, from `/props`
    /// (cached per generation) for an external one.
    async fn ctx_size(&self, endpoint: &Endpoint) -> Option<i64> {
        if endpoint.api_key.is_some() {
            return endpoint.ctx_size.and_then(|n| i64::try_from(n).ok());
        }
        if let Some((generation, ctx)) = self.lock_counts().external_ctx
            && generation == endpoint.generation
        {
            return ctx;
        }
        let ctx = self.client.props_ctx(endpoint.port).await;
        self.lock_counts().external_ctx = Some((endpoint.generation, ctx));
        ctx
    }

    /// Context numbers for the composer. Never fails on server errors:
    /// unknown values are `None`.
    pub async fn context(
        self: &Arc<Self>,
        conversation_id: Option<ConversationId>,
        draft: String,
        mode: ReasoningMode,
    ) -> Result<ContextInfo, IpcError> {
        let Ok((endpoint, _)) = self.endpoint().await else {
            return Ok(ContextInfo {
                limit: None,
                prompt: None,
                reasoning: None,
            });
        };
        let limit = self.ctx_size(&endpoint).await;
        let reasoning = self.reasoning_support(&endpoint, limit).await.ok();
        let sent_mode = reasoning
            .as_ref()
            .filter(|support| !support.modes.is_empty())
            .map(|_| mode);
        let mut messages = match conversation_id {
            None => Vec::new(),
            Some(id) => {
                self.blocking(move |conn| store::active_history(conn, id))
                    .await?
            }
        };
        if !draft.trim().is_empty() {
            messages.push((Role::User, draft));
        }
        let prompt = if messages.is_empty() {
            Some(0)
        } else {
            self.count_prompt(&endpoint, sent_mode, messages).await
        };
        Ok(ContextInfo {
            limit,
            prompt,
            reasoning,
        })
    }

    /// Mode and budget a request goes with (section 6, Р6), decided before
    /// anything is stored so a refusal leaves no message behind:
    /// - a failed capability check refuses: sending without the mode would
    ///   fall back to the template's default reasoning, with no limit;
    /// - a mode that reasons with a trusted budget needs the exact prompt
    ///   size; if it cannot be counted, the request is refused rather than
    ///   sized as an empty prompt;
    /// - without a trusted budget it goes unlimited, and on short or unknown
    ///   room only with the user's consent.
    async fn plan_reasoning(
        self: &Arc<Self>,
        endpoint: &Endpoint,
        n_ctx: Option<i64>,
        exchange: &Exchange,
        choice: ReasoningChoice,
    ) -> Result<(Option<ReasoningMode>, Option<i64>), IpcError> {
        let support = self.reasoning_support(endpoint, n_ctx).await?;
        if support.modes.is_empty() {
            return Ok((None, None));
        }
        let mode = choice.mode;
        if !mode.reasons() || (!support.budget && choice.allow_unlimited) {
            return Ok((Some(mode), None));
        }
        let planned = exchange.clone();
        let history = self
            .blocking(move |conn| store::planned_history(conn, &planned))
            .await?;
        let prompt = self.count_prompt(endpoint, Some(mode), history).await;
        match (support.budget, n_ctx, prompt) {
            (true, Some(n_ctx), Some(prompt)) => {
                Ok((Some(mode), Some(reasoning::budget(n_ctx, prompt))))
            }
            (true, _, _) => Err(error(
                ErrorCode::ReasoningCheckFailed,
                "Не удалось посчитать размер запроса, поэтому нельзя задать лимит рассуждения. \
                 Повторите отправку или выберите режим «Быстрый»",
            )),
            (false, n_ctx, prompt) if reasoning::unlimited_needs_consent(n_ctx, prompt) => {
                Err(error(
                    ErrorCode::ReasoningLimitUnsupported,
                    "Сервер не поддерживает лимит рассуждения, а места в контексте мало: \
                     рассуждение может занять его целиком",
                ))
            }
            (false, _, _) => Ok((Some(mode), None)),
        }
    }

    /// Reasoning support, checked once per runtime generation without
    /// generating (section 6.1): every mode must template with HTTP 200 and
    /// the three prompts must differ, otherwise the server ignores the field
    /// and no mode is offered. The budget is trusted only for a build of
    /// ours that was checked by generating (`reasoning::budget_verified`)
    /// and with a known n_ctx. A server that cannot be reached gives an
    /// error and is checked again next time.
    async fn reasoning_support(
        &self,
        endpoint: &Endpoint,
        n_ctx: Option<i64>,
    ) -> Result<ReasoningSupport, IpcError> {
        let budget = n_ctx.is_some()
            && (self.trust_any_budget
                || reasoning::budget_verified(endpoint.build_commit.as_deref()));
        let cached = self
            .lock_counts()
            .modes
            .as_ref()
            .filter(|(generation, _)| *generation == endpoint.generation)
            .map(|(_, modes)| modes.clone());
        if let Some(modes) = cached {
            return Ok(ReasoningSupport { modes, budget });
        }
        let target = Target {
            port: endpoint.port,
            api_key: endpoint.api_key.as_deref(),
        };
        let failed = || {
            error(
                ErrorCode::ReasoningCheckFailed,
                "Не удалось проверить, какие режимы рассуждения поддерживает сервер. \
                 Повторите отправку",
            )
        };
        let probe = [(Role::User, "ping".to_owned())];
        // The checked build with the Bonsai template supports every mode, so
        // anything else there is a failure, never "no modes": without a mode
        // the template would reason by its default, with no limit.
        let trusted =
            self.trust_any_budget || reasoning::budget_verified(endpoint.build_commit.as_deref());
        // The template must work without the field first: then an error with
        // a mode is about the mode, not a busy or broken server.
        match self.client.apply_template(target, &probe, None).await {
            Ok(_) => {}
            Err(ClientError::Server {
                status: 404 | 501, ..
            }) if !trusted => {
                // No `/apply-template` at all: a definite "no modes".
                self.lock_counts().modes = Some((endpoint.generation, Vec::new()));
                return Ok(ReasoningSupport {
                    modes: Vec::new(),
                    budget,
                });
            }
            Err(err) => {
                tracing::warn!(error = %err, "reasoning capability check failed");
                return Err(failed());
            }
        }
        let mut prompts = Vec::new();
        for mode in ReasoningMode::ALL {
            match self.probe_mode(target, &probe, mode).await {
                ModeProbe::Prompt(prompt) => prompts.push(prompt),
                ModeProbe::Rejected(reason) if !trusted => {
                    tracing::info!(%reason, "reasoning modes not supported by the template");
                    break;
                }
                ModeProbe::Rejected(reason) | ModeProbe::Failed(reason) => {
                    tracing::warn!(%reason, "reasoning capability check failed");
                    return Err(failed());
                }
            }
        }
        let distinct = prompts.len() == ReasoningMode::ALL.len()
            && prompts[0] != prompts[1]
            && prompts[1] != prompts[2]
            && prompts[0] != prompts[2];
        let modes = if distinct {
            ReasoningMode::ALL.to_vec()
        } else if trusted {
            tracing::warn!("reasoning modes do not change the template on the checked build");
            return Err(failed());
        } else {
            Vec::new()
        };
        self.lock_counts().modes = Some((endpoint.generation, modes.clone()));
        Ok(ReasoningSupport { modes, budget })
    }

    /// One mode of the capability check. The template rejecting the value
    /// (HTTP 400, 422 or 500, or an answer that is not a prompt) is taken as
    /// definite only if it repeats: a single HTTP 500 may be a hiccup of a
    /// working server. Anything else (no connection, timeout, busy) is a
    /// failure to be checked again later.
    async fn probe_mode(
        &self,
        target: Target<'_>,
        probe: &[(Role, String)],
        mode: ReasoningMode,
    ) -> ModeProbe {
        let mut last = String::new();
        for _ in 0..2 {
            match self.client.apply_template(target, probe, Some(mode)).await {
                Ok(prompt) => return ModeProbe::Prompt(prompt),
                Err(
                    err @ (ClientError::Server {
                        status: 400 | 422 | 500,
                        ..
                    }
                    | ClientError::Invalid(_)),
                ) => last = err.to_string(),
                Err(err) => return ModeProbe::Failed(err.to_string()),
            }
        }
        ModeProbe::Rejected(last)
    }

    async fn count_prompt(
        &self,
        endpoint: &Endpoint,
        mode: Option<ReasoningMode>,
        messages: Vec<(Role, String)>,
    ) -> Option<i64> {
        let key = (endpoint.generation, mode, messages);
        if let Some((cached, tokens)) = &self.lock_counts().prompt
            && *cached == key
        {
            return Some(*tokens);
        }
        let target = Target {
            port: endpoint.port,
            api_key: endpoint.api_key.as_deref(),
        };
        let tokens = self.client.count_prompt(target, &key.2, mode).await.ok()?;
        self.lock_counts().prompt = Some((key, tokens));
        Some(tokens)
    }
}

/// Outcome of checking one reasoning mode against the template.
enum ModeProbe {
    Prompt(String),
    /// The template rejected the value twice.
    Rejected(String),
    /// The check itself did not work.
    Failed(String),
}

/// A conversation opened in the chat page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub conversation: store::ConversationSummary,
    #[serde(flatten)]
    pub page: store::BranchPage,
    /// Message to scroll to (search hit), if any.
    pub focus_message_id: Option<MessageId>,
}

pub const PAGE_SIZE: usize = 50;

/// What a branch-changing operation touches.
#[derive(Debug, Clone, Copy)]
enum BranchTarget {
    Conversation(ConversationId),
    Message(MessageId),
}

impl ChatService {
    /// Runs a read-only store operation on a blocking thread.
    async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&rusqlite::Connection) -> store::StoreResult<T> + Send + 'static,
    ) -> Result<T, IpcError> {
        self.blocking(f).await
    }

    /// Runs a store operation that changes or removes the active branch of a
    /// conversation. The slot lock is held during the write, so a generation
    /// cannot start between the check and the change.
    async fn change_branch<T: Send + 'static>(
        self: &Arc<Self>,
        target: BranchTarget,
        f: impl FnOnce(&rusqlite::Connection, ConversationId) -> store::StoreResult<T> + Send + 'static,
    ) -> Result<T, IpcError> {
        let service = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let storage = service.state.storage().ok_or_else(storage_unavailable)?;
            storage
                .with_conn(|conn| {
                    Ok((|| {
                        let conversation_id = match target {
                            BranchTarget::Conversation(id) => {
                                store::conversation(conn, id).map_err(store_error)?;
                                id
                            }
                            BranchTarget::Message(id) => {
                                store::message(conn, id)
                                    .map_err(store_error)?
                                    .conversation_id
                            }
                        };
                        let slot = service.lock_slot();
                        ensure_idle(slot.as_ref(), conversation_id)?;
                        let result = f(conn, conversation_id).map_err(store_error);
                        drop(slot);
                        result
                    })())
                })
                .map_err(|e| store_error(StoreError::Storage(e)))?
        })
        .await
        .map_err(|_| error(ErrorCode::Internal, "Внутренняя ошибка чата"))?
    }

    pub async fn list(
        self: &Arc<Self>,
        cursor: Option<store::ListCursor>,
        limit: u32,
    ) -> Result<store::ConversationPage, IpcError> {
        self.read(move |conn| store::list(conn, cursor.as_ref(), limit))
            .await
    }

    pub async fn search(
        self: &Arc<Self>,
        query: String,
        limit: usize,
    ) -> Result<Vec<store::SearchHit>, IpcError> {
        self.read(move |conn| store::search(conn, &query, limit))
            .await
    }

    /// Opens a conversation. With `focus`, the branch containing that message
    /// becomes active first (a search hit in another version); refused while
    /// that conversation is generating, then it opens as it is.
    pub async fn open(
        self: &Arc<Self>,
        conversation_id: ConversationId,
        focus: Option<MessageId>,
    ) -> Result<Opened, IpcError> {
        let mut focus_message_id = None;
        if let Some(message_id) = focus {
            match self
                .change_branch(BranchTarget::Message(message_id), move |conn, conv| {
                    if conv != conversation_id {
                        return Err(StoreError::NotFound);
                    }
                    store::focus(conn, message_id)
                })
                .await
            {
                Ok(_) => focus_message_id = Some(message_id),
                Err(err) if err.code == ErrorCode::GenerationActive => {}
                Err(err) => return Err(err),
            }
        }
        let (conversation, page) = self
            .read(move |conn| {
                Ok((
                    store::conversation(conn, conversation_id)?,
                    store::branch_page(conn, conversation_id, None, PAGE_SIZE)?,
                ))
            })
            .await?;
        Ok(Opened {
            conversation,
            page,
            focus_message_id,
        })
    }

    pub async fn load_earlier(
        self: &Arc<Self>,
        conversation_id: ConversationId,
        before: MessageId,
        limit: usize,
    ) -> Result<store::BranchPage, IpcError> {
        self.read(move |conn| store::branch_page(conn, conversation_id, Some(before), limit))
            .await
    }

    /// Shows another version of a message (‹ n/m ›); the sub-branch chosen
    /// earlier under it comes back.
    pub async fn select_version(
        self: &Arc<Self>,
        message_id: MessageId,
    ) -> Result<Opened, IpcError> {
        let conversation_id = self
            .change_branch(BranchTarget::Message(message_id), move |conn, _| {
                store::select_version(conn, message_id)
            })
            .await?;
        self.open(conversation_id, None).await
    }

    pub async fn set_reasoning_mode(
        self: &Arc<Self>,
        conversation_id: ConversationId,
        mode: ReasoningMode,
    ) -> Result<store::ConversationSummary, IpcError> {
        self.read(move |conn| store::set_reasoning_mode(conn, conversation_id, mode))
            .await
    }

    pub async fn rename(
        self: &Arc<Self>,
        conversation_id: ConversationId,
        title: String,
    ) -> Result<store::ConversationSummary, IpcError> {
        let title = title.trim().to_owned();
        if title.is_empty() || title.chars().count() > store::MAX_TITLE_CHARS {
            return Err(error(
                ErrorCode::InvalidArgument,
                "Название должно содержать от 1 до 200 символов",
            ));
        }
        self.read(move |conn| store::rename(conn, conversation_id, &title))
            .await
    }

    pub async fn delete(self: &Arc<Self>, conversation_id: ConversationId) -> Result<(), IpcError> {
        self.change_branch(BranchTarget::Conversation(conversation_id), |conn, id| {
            store::delete(conn, id)
        })
        .await
    }
}

/// `GENERATION_ACTIVE` while a reply is generated in this conversation (or a
/// request is reserved and its conversation is not stored yet).
fn ensure_idle(slot: Option<&Slot>, conversation_id: ConversationId) -> Result<(), IpcError> {
    match slot {
        Some(slot)
            if slot.conversation_id == Some(conversation_id) || slot.conversation_id.is_none() =>
        {
            Err(error(
                ErrorCode::GenerationActive,
                "Идёт генерация ответа в этом диалоге; сначала остановите её",
            ))
        }
        _ => Ok(()),
    }
}

fn code_name(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::RuntimeStopped => "RUNTIME_STOPPED",
        ErrorCode::ConnectionLost => "CONNECTION_LOST",
        ErrorCode::Timeout => "TIMEOUT",
        ErrorCode::ContextExceeded => "CONTEXT_EXCEEDED",
        ErrorCode::ResponseTooLarge => "RESPONSE_TOO_LARGE",
        ErrorCode::ResponseInvalid => "RESPONSE_INVALID",
        ErrorCode::ServerError => "SERVER_ERROR",
        ErrorCode::StorageFailure | ErrorCode::StorageUnavailable => "STORAGE_FAILURE",
        _ => "INTERNAL",
    }
}

fn validate(exchange: &Exchange) -> Result<(), IpcError> {
    let text = match exchange {
        Exchange::Send { text, .. } | Exchange::Edit { text, .. } => text,
        Exchange::Regenerate { .. } => return Ok(()),
    };
    if text.trim().is_empty() {
        return Err(error(ErrorCode::InvalidArgument, "Сообщение пустое"));
    }
    if text.len() > MAX_USER_MESSAGE_BYTES {
        return Err(error(
            ErrorCode::InvalidArgument,
            "Сообщение длиннее 256 КиБ",
        ));
    }
    Ok(())
}
