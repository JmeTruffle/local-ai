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

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use super::client::{ChatClient, ClientError, MAX_REPLY_BYTES, StreamItem, Target};
use super::store::{
    self, Begun, ConversationId, Exchange, MessageId, MessageView, Outcome, ReplyMeta, Status,
    StoreError, Usage,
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

/// Context size for the composer. Token numbers come from the server
/// (`/apply-template` + `/tokenize`); `None` when unavailable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextInfo {
    pub limit: Option<i64>,
    /// Exact prompt of the active branch, as the server builds it.
    pub history: Option<i64>,
    /// Tokens of the draft text alone. The real prompt is a few template
    /// tokens larger, so `history + draft >= limit` surely overflows.
    pub draft: Option<i64>,
}

struct Slot {
    request_id: u64,
    conversation_id: Option<ConversationId>,
    assistant_message_id: Option<MessageId>,
    cancel: watch::Sender<bool>,
}

/// Runtime generation, conversation and leaf of the active branch.
type HistoryKey = (u64, ConversationId, Option<MessageId>);

#[derive(Default)]
struct CountCache {
    /// (runtime generation, conversation, leaf) -> exact history tokens.
    history: Option<(HistoryKey, i64)>,
    /// runtime generation -> n_ctx of an external server.
    external_ctx: Option<(u64, Option<i64>)>,
}

pub struct ChatService {
    state: Arc<AppState>,
    supervisor: Option<Supervisor>,
    gate: Arc<MaintenanceGate>,
    client: ChatClient,
    notice: NoticeFn,
    next_request: AtomicU64,
    slot: Mutex<Option<Slot>>,
    idle: watch::Sender<bool>,
    counts: Mutex<CountCache>,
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
    decode_tps: Option<f64>,
    reasoning_started: Option<Instant>,
    reasoning_ms: Option<i64>,
    pending_content: String,
    pending_reasoning: String,
    seq: u64,
}

impl Reply {
    fn add(&mut self, content: Option<String>, reasoning: Option<String>) -> Result<(), IpcError> {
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
    _pass: TaskPass,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        *self.service.lock_slot() = None;
        self.service.idle.send_replace(true);
        (self.service.notice)(None);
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
        Ok(Arc::new(Self {
            state,
            supervisor,
            gate,
            client,
            notice,
            next_request: AtomicU64::new(1),
            slot: Mutex::new(None),
            idle: watch::channel(true).0,
            counts: Mutex::new(CountCache::default()),
        }))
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
        if let Some(slot) = self.lock_slot().as_ref() {
            slot.cancel.send_replace(true);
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
        sink: Arc<dyn EventSink>,
    ) -> Result<Started, IpcError> {
        validate(&exchange)?;
        let request_id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (cancel, cancelled) = watch::channel(false);
        {
            let mut slot = self.lock_slot();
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
                *self.lock_slot() = None;
                self.idle.send_replace(true);
                return Err(err);
            }
        };
        let guard = SlotGuard {
            service: Arc::clone(self),
            _pass: pass,
        };
        let (endpoint, active) = self.endpoint().await?;
        let ctx_size = self.ctx_size(&endpoint).await;
        let meta = ReplyMeta {
            model_label: self.model_label(&endpoint).await,
            ctx_size,
        };
        let begun = self
            .blocking(move |conn| store::begin_exchange(conn, &exchange, &meta))
            .await?;
        let conversation_id = begun.conversation.id;
        let assistant_id = begun.assistant_message.id;
        if let Some(slot) = self.lock_slot().as_mut() {
            slot.conversation_id = Some(conversation_id);
            slot.assistant_message_id = Some(assistant_id);
        }
        (self.notice)(self.active());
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
                end = self.stream(request_id, assistant_id, &endpoint, &mut reply, sink.as_ref()) => end,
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
            decode_tps: reply.decode_tps,
            reasoning_ms: reply.reasoning_ms,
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
        endpoint: &Endpoint,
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
        let mut stream = match self.client.stream(target, &history).await {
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
                    Ok(Some(StreamItem::Usage { usage, decode_tps })) => {
                        reply.usage = Some(usage);
                        reply.decode_tps = decode_tps;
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

    /// Context numbers for the composer. Never blocks on errors: unknown
    /// values are `None`.
    pub async fn context(
        self: &Arc<Self>,
        conversation_id: Option<ConversationId>,
        draft: String,
    ) -> Result<ContextInfo, IpcError> {
        let Ok((endpoint, _)) = self.endpoint().await else {
            return Ok(ContextInfo {
                limit: None,
                history: None,
                draft: None,
            });
        };
        let limit = self.ctx_size(&endpoint).await;
        let target = Target {
            port: endpoint.port,
            api_key: endpoint.api_key.as_deref(),
        };
        let history = match conversation_id {
            None => Some(0),
            Some(id) => self.history_tokens(&endpoint, target, id).await?,
        };
        let draft = if draft.trim().is_empty() {
            Some(0)
        } else {
            self.client.count_text(target, &draft, false).await.ok()
        };
        Ok(ContextInfo {
            limit,
            history,
            draft,
        })
    }

    async fn history_tokens(
        self: &Arc<Self>,
        endpoint: &Endpoint,
        target: Target<'_>,
        conversation_id: ConversationId,
    ) -> Result<Option<i64>, IpcError> {
        let (leaf, history) = self
            .blocking(move |conn| {
                let leaf = store::active_path(conn, conversation_id)?.last().copied();
                Ok((leaf, store::active_history(conn, conversation_id)?))
            })
            .await?;
        if history.is_empty() {
            return Ok(Some(0));
        }
        let key = (endpoint.generation, conversation_id, leaf);
        if let Some((cached, tokens)) = self.lock_counts().history
            && cached == key
        {
            return Ok(Some(tokens));
        }
        // The prompt for the next message: history plus the generation prompt.
        let tokens = self.client.count_prompt(target, &history).await.ok();
        if let Some(tokens) = tokens {
            self.lock_counts().history = Some((key, tokens));
        }
        Ok(tokens)
    }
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
