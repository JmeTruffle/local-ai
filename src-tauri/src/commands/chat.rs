//! IPC for chat and history (stage 3). Validation of IPC arguments only;
//! the logic lives in `chat::service`. No URL, port or key reaches the WebView.

use std::sync::Arc;

use tauri::State;
use tauri::ipc::Channel;

use crate::chat::reasoning::ReasoningMode;
use crate::chat::service::{
    ActiveGeneration, ChatEvent, ChatService, ContextInfo, EventSink, Opened, ReasoningChoice,
    Started,
};
use crate::chat::store::{
    BranchPage, ConversationId, ConversationPage, ConversationSummary, Exchange, ListCursor,
    MessageId, SearchHit,
};
use crate::error::{ErrorCode, IpcError};

/// The chat service, or why it could not be created.
pub struct ChatState(pub Result<Arc<ChatService>, String>);

impl ChatState {
    fn get(&self) -> Result<&Arc<ChatService>, IpcError> {
        self.0
            .as_ref()
            .map_err(|reason| IpcError::new(ErrorCode::Internal, reason.clone()))
    }
}

impl EventSink for Channel<ChatEvent> {
    fn send(&self, event: ChatEvent) {
        // A reloaded WebView drops the channel; the generation goes on and
        // the result is stored.
        if Channel::send(self, event).is_err() {
            tracing::debug!("chat event channel closed");
        }
    }
}

const MAX_LIST: u32 = 100;
const MAX_SEARCH: usize = 50;
const MAX_QUERY_CHARS: usize = 200;

fn invalid(message: &str) -> IpcError {
    IpcError::new(ErrorCode::InvalidArgument, message)
}

fn positive_id(id: i64) -> Result<i64, IpcError> {
    if id > 0 {
        Ok(id)
    } else {
        Err(invalid("Недопустимый идентификатор"))
    }
}

#[tauri::command]
pub async fn chat_list(
    chat: State<'_, ChatState>,
    cursor: Option<ListCursor>,
    limit: Option<u32>,
) -> Result<ConversationPage, IpcError> {
    let limit = limit.unwrap_or(MAX_LIST);
    if !(1..=MAX_LIST).contains(&limit) {
        return Err(invalid("Недопустимый размер страницы"));
    }
    if let Some(cursor) = &cursor {
        positive_id(cursor.id)?;
        if cursor.updated_at.len() > 64 {
            return Err(invalid("Недопустимый курсор"));
        }
    }
    chat.get()?.list(cursor, limit).await
}

#[tauri::command]
pub async fn chat_search(
    chat: State<'_, ChatState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchHit>, IpcError> {
    let limit = limit.unwrap_or(MAX_SEARCH).clamp(1, MAX_SEARCH);
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(invalid("Поисковый запрос длиннее 200 символов"));
    }
    chat.get()?.search(query, limit).await
}

#[tauri::command]
pub async fn chat_open(
    chat: State<'_, ChatState>,
    conversation_id: ConversationId,
    focus_message_id: Option<MessageId>,
) -> Result<Opened, IpcError> {
    let focus = focus_message_id.map(positive_id).transpose()?;
    chat.get()?.open(positive_id(conversation_id)?, focus).await
}

#[tauri::command]
pub async fn chat_load_earlier(
    chat: State<'_, ChatState>,
    conversation_id: ConversationId,
    before_message_id: MessageId,
    limit: Option<usize>,
) -> Result<BranchPage, IpcError> {
    let limit = limit
        .unwrap_or(crate::chat::service::PAGE_SIZE)
        .clamp(1, 100);
    chat.get()?
        .load_earlier(
            positive_id(conversation_id)?,
            positive_id(before_message_id)?,
            limit,
        )
        .await
}

#[tauri::command]
pub async fn chat_rename(
    chat: State<'_, ChatState>,
    conversation_id: ConversationId,
    title: String,
) -> Result<ConversationSummary, IpcError> {
    chat.get()?
        .rename(positive_id(conversation_id)?, title)
        .await
}

#[tauri::command]
pub async fn chat_delete(
    chat: State<'_, ChatState>,
    conversation_id: ConversationId,
) -> Result<(), IpcError> {
    chat.get()?.delete(positive_id(conversation_id)?).await
}

#[tauri::command]
pub async fn chat_send(
    chat: State<'_, ChatState>,
    conversation_id: Option<ConversationId>,
    text: String,
    reasoning_mode: ReasoningMode,
    allow_unlimited_reasoning: bool,
    on_event: Channel<ChatEvent>,
) -> Result<Started, IpcError> {
    let conversation_id = conversation_id.map(positive_id).transpose()?;
    chat.get()?
        .start(
            Exchange::Send {
                conversation_id,
                text,
            },
            ReasoningChoice {
                mode: reasoning_mode,
                allow_unlimited: allow_unlimited_reasoning,
            },
            Arc::new(on_event),
        )
        .await
}

#[tauri::command]
pub async fn chat_edit(
    chat: State<'_, ChatState>,
    user_message_id: MessageId,
    text: String,
    reasoning_mode: ReasoningMode,
    allow_unlimited_reasoning: bool,
    on_event: Channel<ChatEvent>,
) -> Result<Started, IpcError> {
    chat.get()?
        .start(
            Exchange::Edit {
                user_message_id: positive_id(user_message_id)?,
                text,
            },
            ReasoningChoice {
                mode: reasoning_mode,
                allow_unlimited: allow_unlimited_reasoning,
            },
            Arc::new(on_event),
        )
        .await
}

#[tauri::command]
pub async fn chat_regenerate(
    chat: State<'_, ChatState>,
    assistant_message_id: MessageId,
    reasoning_mode: ReasoningMode,
    allow_unlimited_reasoning: bool,
    on_event: Channel<ChatEvent>,
) -> Result<Started, IpcError> {
    chat.get()?
        .start(
            Exchange::Regenerate {
                assistant_message_id: positive_id(assistant_message_id)?,
            },
            ReasoningChoice {
                mode: reasoning_mode,
                allow_unlimited: allow_unlimited_reasoning,
            },
            Arc::new(on_event),
        )
        .await
}

#[tauri::command]
pub async fn chat_select_version(
    chat: State<'_, ChatState>,
    message_id: MessageId,
) -> Result<Opened, IpcError> {
    chat.get()?.select_version(positive_id(message_id)?).await
}

#[tauri::command]
pub async fn chat_cancel(chat: State<'_, ChatState>, request_id: u64) -> Result<(), IpcError> {
    chat.get()?.cancel(request_id);
    Ok(())
}

#[tauri::command]
pub async fn chat_active(chat: State<'_, ChatState>) -> Result<Option<ActiveGeneration>, IpcError> {
    Ok(chat.get()?.active())
}

#[tauri::command]
pub async fn chat_context(
    chat: State<'_, ChatState>,
    conversation_id: Option<ConversationId>,
    draft: String,
    reasoning_mode: ReasoningMode,
) -> Result<ContextInfo, IpcError> {
    if draft.len() > crate::chat::service::MAX_USER_MESSAGE_BYTES {
        return Err(invalid("Сообщение длиннее 256 КиБ"));
    }
    let conversation_id = conversation_id.map(positive_id).transpose()?;
    chat.get()?
        .context(conversation_id, draft, reasoning_mode)
        .await
}

/// Remembers the reasoning mode chosen in a chat. The value is one of the
/// enum's names (checked by deserialization).
#[tauri::command]
pub async fn chat_set_reasoning_mode(
    chat: State<'_, ChatState>,
    conversation_id: ConversationId,
    reasoning_mode: ReasoningMode,
) -> Result<ConversationSummary, IpcError> {
    chat.get()?
        .set_reasoning_mode(positive_id(conversation_id)?, reasoning_mode)
        .await
}

/// Opens an http(s) link from a reply in the default browser, after the
/// user confirmed it in the UI.
#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), IpcError> {
    let url = crate::folders::validate_url(&url)?;
    tauri::async_runtime::spawn_blocking(move || crate::folders::open_url(&url))
        .await
        .map_err(|_| IpcError::new(ErrorCode::Internal, "Внутренняя ошибка"))?
}
