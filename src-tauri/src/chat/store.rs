//! Conversations and messages in SQLite (migration 0003). Synchronous; call
//! through `Storage::with_conn` on a blocking thread.
//!
//! The tree rules (same conversation, alternating roles, immutable parent,
//! direct active child) are also enforced by triggers; the checks here give
//! clear errors and keep the triggers as the last line of defence.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;

use super::client::Timings;
use super::reasoning::ReasoningMode;
use super::title;
use crate::storage::StorageError;

pub type ConversationId = i64;
pub type MessageId = i64;

/// Upper bound of the active branch walk. Cycles are impossible (parents are
/// immutable and exist before their children); this only bounds a damaged file.
const MAX_DEPTH: i64 = 100_000;
pub const MAX_TITLE_CHARS: usize = 200;
const SNIPPET_CHARS: usize = 160;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")]
    NotFound,
    #[error("conflict: {0}")]
    Conflict(&'static str),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Storage(StorageError::Sqlite(error))
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }

    fn parse(value: &str) -> rusqlite::Result<Self> {
        match value {
            "user" => Ok(Self::User),
            "assistant" => Ok(Self::Assistant),
            _ => Err(invalid_text("role", value)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Complete,
    Streaming,
    Cancelled,
    Error,
    Interrupted,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Streaming => "streaming",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
            Self::Interrupted => "interrupted",
        }
    }

    fn parse(value: &str) -> rusqlite::Result<Self> {
        match value {
            "complete" => Ok(Self::Complete),
            "streaming" => Ok(Self::Streaming),
            "cancelled" => Ok(Self::Cancelled),
            "error" => Ok(Self::Error),
            "interrupted" => Ok(Self::Interrupted),
            _ => Err(invalid_text("status", value)),
        }
    }
}

fn invalid_text(column: &'static str, value: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidColumnType(0, format!("{column}={value}"), rusqlite::types::Type::Text)
}

/// Whether a message is sent to the model as history (plan, section 16):
/// user messages always; replies only with text and not failed. Reasoning is
/// never sent.
pub fn in_context(role: Role, status: Status, content: &str) -> bool {
    match role {
        Role::User => true,
        Role::Assistant => {
            !content.is_empty()
                && matches!(
                    status,
                    Status::Complete | Status::Cancelled | Status::Interrupted
                )
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSummary {
    pub id: ConversationId,
    pub title: String,
    pub title_is_auto: bool,
    /// Chosen in this chat; `None` = the default from settings.
    pub reasoning_mode: Option<ReasoningMode>,
    pub created_at: String,
    pub updated_at: String,
}

fn mode_column(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<ReasoningMode>> {
    row.get::<_, Option<String>>(index)?
        .map(|value| {
            ReasoningMode::parse(&value).ok_or_else(|| invalid_text("reasoning_mode", &value))
        })
        .transpose()
}

fn summary_from_row(row: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    Ok(ConversationSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        title_is_auto: row.get::<_, String>(2)? == "auto",
        reasoning_mode: mode_column(row, 5)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

const SUMMARY_COLUMNS: &str = "id, title, title_source, created_at, updated_at, reasoning_mode";

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cached_tokens: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    pub id: MessageId,
    pub conversation_id: ConversationId,
    pub parent_id: Option<MessageId>,
    pub role: Role,
    pub content: String,
    pub reasoning: Option<String>,
    pub status: Status,
    pub finish_reason: Option<String>,
    pub error_code: Option<String>,
    pub model_label: Option<String>,
    pub usage: Option<Usage>,
    pub ctx_size: Option<i64>,
    pub decode_tps: Option<f64>,
    pub reasoning_ms: Option<i64>,
    /// From sending the request to the first delta (reasoning or answer).
    pub ttft_ms: Option<i64>,
    /// From sending the request to the first answer delta.
    pub answer_ms: Option<i64>,
    pub prompt_tps: Option<f64>,
    pub prompt_ms: Option<i64>,
    /// Prompt tokens processed for this reply (the rest came from cache).
    pub prompt_n: Option<i64>,
    pub draft_n: Option<i64>,
    pub draft_accepted: Option<i64>,
    /// Mode the reply was generated with; `None` if none was sent.
    pub reasoning_mode: Option<ReasoningMode>,
    /// `reasoning_budget_tokens` sent, if any.
    pub reasoning_budget: Option<i64>,
    pub created_at: String,
    /// 1-based position among versions (siblings with the same parent).
    pub version: u32,
    pub version_count: u32,
    pub prev_version_id: Option<MessageId>,
    pub next_version_id: Option<MessageId>,
    pub in_context: bool,
}

const MESSAGE_COLUMNS: &str = "id, conversation_id, parent_id, role, content, reasoning, status, \
     finish_reason, error_code, model_label, prompt_tokens, completion_tokens, cached_tokens, \
     ctx_size, decode_tps, reasoning_ms, created_at, ttft_ms, answer_ms, prompt_tps, prompt_ms, \
     prompt_n, draft_n, draft_accepted, reasoning_mode, reasoning_budget";

fn message_from_row(row: &Row<'_>) -> rusqlite::Result<MessageView> {
    let role = Role::parse(&row.get::<_, String>(3)?)?;
    let status = Status::parse(&row.get::<_, String>(6)?)?;
    let content: String = row.get(4)?;
    let prompt: Option<i64> = row.get(10)?;
    let completion: Option<i64> = row.get(11)?;
    let cached: Option<i64> = row.get(12)?;
    Ok(MessageView {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        parent_id: row.get(2)?,
        role,
        in_context: in_context(role, status, &content),
        content,
        reasoning: row.get(5)?,
        status,
        finish_reason: row.get(7)?,
        error_code: row.get(8)?,
        model_label: row.get(9)?,
        usage: prompt.zip(completion).map(|(p, c)| Usage {
            prompt_tokens: p,
            completion_tokens: c,
            cached_tokens: cached,
        }),
        ctx_size: row.get(13)?,
        decode_tps: row.get(14)?,
        reasoning_ms: row.get(15)?,
        created_at: row.get(16)?,
        ttft_ms: row.get(17)?,
        answer_ms: row.get(18)?,
        prompt_tps: row.get(19)?,
        prompt_ms: row.get(20)?,
        prompt_n: row.get(21)?,
        draft_n: row.get(22)?,
        draft_accepted: row.get(23)?,
        reasoning_mode: mode_column(row, 24)?,
        reasoning_budget: row.get(25)?,
        version: 1,
        version_count: 1,
        prev_version_id: None,
        next_version_id: None,
    })
}

fn begin(conn: &Connection) -> StoreResult<Transaction<'_>> {
    Ok(Transaction::new_unchecked(
        conn,
        TransactionBehavior::Immediate,
    )?)
}

// --- recovery ---------------------------------------------------------------

/// Replies left `streaming` by a crash become `interrupted`; the text saved
/// before the crash stays. Returns the number of recovered replies.
pub fn recover_interrupted(conn: &Connection) -> Result<usize, StorageError> {
    Ok(conn.execute(
        "UPDATE messages SET status = 'interrupted',
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE status = 'streaming'",
        [],
    )?)
}

// --- conversations ------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, serde::Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListCursor {
    pub updated_at: String,
    pub id: ConversationId,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationPage {
    pub items: Vec<ConversationSummary>,
    pub next_cursor: Option<ListCursor>,
}

/// Newest first, keyset pagination by `(updated_at, id)`.
pub fn list(
    conn: &Connection,
    cursor: Option<&ListCursor>,
    limit: u32,
) -> StoreResult<ConversationPage> {
    let fetch = i64::from(limit) + 1;
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM conversations
         WHERE ?1 IS NULL OR (updated_at, id) < (?1, ?2)
         ORDER BY updated_at DESC, id DESC LIMIT ?3"
    ))?;
    let mut items = statement
        .query_map(
            params![
                cursor.map(|c| c.updated_at.as_str()),
                cursor.map(|c| c.id),
                fetch
            ],
            summary_from_row,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let next_cursor = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|last| ListCursor {
            updated_at: last.updated_at.clone(),
            id: last.id,
        })
    } else {
        None
    };
    Ok(ConversationPage { items, next_cursor })
}

pub fn conversation(conn: &Connection, id: ConversationId) -> StoreResult<ConversationSummary> {
    conn.query_row(
        &format!("SELECT {SUMMARY_COLUMNS} FROM conversations WHERE id = ?1"),
        params![id],
        summary_from_row,
    )
    .optional()?
    .ok_or(StoreError::NotFound)
}

/// Remembers the mode chosen in a chat (used by its next requests).
pub fn set_reasoning_mode(
    conn: &Connection,
    id: ConversationId,
    mode: ReasoningMode,
) -> StoreResult<ConversationSummary> {
    let changed = conn.execute(
        "UPDATE conversations SET reasoning_mode = ?2 WHERE id = ?1",
        params![id, mode.as_str()],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    conversation(conn, id)
}

pub fn rename(
    conn: &Connection,
    id: ConversationId,
    title: &str,
) -> StoreResult<ConversationSummary> {
    let changed = conn.execute(
        "UPDATE conversations SET title = ?2, title_source = 'user' WHERE id = ?1",
        params![id, title],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    conversation(conn, id)
}

/// Deletes the conversation and all its messages in one transaction.
pub fn delete(conn: &Connection, id: ConversationId) -> StoreResult<()> {
    let tx = begin(conn)?;
    // Clear the links first so the cascade does not have to resolve them.
    tx.execute(
        "UPDATE conversations SET active_root_id = NULL WHERE id = ?1",
        params![id],
    )?;
    tx.execute(
        "UPDATE messages SET active_child_id = NULL WHERE conversation_id = ?1",
        params![id],
    )?;
    let changed = tx.execute("DELETE FROM conversations WHERE id = ?1", params![id])?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    tx.commit()?;
    Ok(())
}

// --- active branch ------------------------------------------------------------

/// Message ids of the active branch, root first.
pub fn active_path(conn: &Connection, id: ConversationId) -> StoreResult<Vec<MessageId>> {
    let mut statement = conn.prepare_cached(
        "WITH RECURSIVE path(id, depth) AS (
             SELECT active_root_id, 0 FROM conversations
             WHERE id = ?1 AND active_root_id IS NOT NULL
             UNION ALL
             SELECT m.active_child_id, p.depth + 1 FROM path p JOIN messages m ON m.id = p.id
             WHERE m.active_child_id IS NOT NULL AND p.depth < ?2
         )
         SELECT id FROM path ORDER BY depth",
    )?;
    let ids = statement
        .query_map(params![id, MAX_DEPTH], |row| row.get(0))?
        .collect::<Result<Vec<MessageId>, _>>()?;
    Ok(ids)
}

pub fn message(conn: &Connection, id: MessageId) -> StoreResult<MessageView> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"
    ))?;
    let mut view = statement
        .query_row(params![id], message_from_row)
        .optional()?
        .ok_or(StoreError::NotFound)?;
    fill_versions(conn, &mut view)?;
    Ok(view)
}

fn fill_versions(conn: &Connection, view: &mut MessageView) -> StoreResult<()> {
    let mut statement = conn.prepare_cached(
        "SELECT id FROM messages WHERE conversation_id = ?1 AND parent_id IS ?2 ORDER BY id",
    )?;
    let siblings = statement
        .query_map(params![view.conversation_id, view.parent_id], |row| {
            row.get::<_, MessageId>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let index = siblings
        .iter()
        .position(|&id| id == view.id)
        .ok_or(StoreError::NotFound)?;
    view.version = u32::try_from(index + 1).unwrap_or(u32::MAX);
    view.version_count = u32::try_from(siblings.len()).unwrap_or(u32::MAX);
    view.prev_version_id = index.checked_sub(1).map(|i| siblings[i]);
    view.next_version_id = siblings.get(index + 1).copied();
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchPage {
    pub messages: Vec<MessageView>,
    pub has_earlier: bool,
}

/// The last `limit` messages of the active branch before `before` (or the end).
pub fn branch_page(
    conn: &Connection,
    id: ConversationId,
    before: Option<MessageId>,
    limit: usize,
) -> StoreResult<BranchPage> {
    let path = active_path(conn, id)?;
    let end = match before {
        Some(before) => path
            .iter()
            .position(|&m| m == before)
            .ok_or(StoreError::NotFound)?,
        None => path.len(),
    };
    let start = end.saturating_sub(limit);
    let messages = path[start..end]
        .iter()
        .map(|&m| message(conn, m))
        .collect::<StoreResult<Vec<_>>>()?;
    Ok(BranchPage {
        messages,
        has_earlier: start > 0,
    })
}

/// Makes `id` the selected version at its level. Its descendants keep the
/// choice made earlier, so the old sub-branch comes back.
pub fn select_version(conn: &Connection, id: MessageId) -> StoreResult<ConversationId> {
    let tx = begin(conn)?;
    let (conversation_id, parent_id) = tx
        .query_row(
            "SELECT conversation_id, parent_id FROM messages WHERE id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get::<_, ConversationId>(0)?,
                    row.get::<_, Option<MessageId>>(1)?,
                ))
            },
        )
        .optional()?
        .ok_or(StoreError::NotFound)?;
    point_to(&tx, conversation_id, parent_id, id)?;
    tx.commit()?;
    Ok(conversation_id)
}

/// Makes the branch that contains `id` active (search hit in another
/// version): every ancestor selects the child on the way to `id`.
pub fn focus(conn: &Connection, id: MessageId) -> StoreResult<ConversationId> {
    let tx = begin(conn)?;
    let conversation_id: ConversationId = tx
        .query_row(
            "SELECT conversation_id FROM messages WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(StoreError::NotFound)?;
    let mut current = id;
    for _ in 0..MAX_DEPTH {
        let parent: Option<MessageId> = tx.query_row(
            "SELECT parent_id FROM messages WHERE id = ?1",
            params![current],
            |row| row.get(0),
        )?;
        point_to(&tx, conversation_id, parent, current)?;
        match parent {
            Some(parent) => current = parent,
            None => break,
        }
    }
    tx.commit()?;
    Ok(conversation_id)
}

fn point_to(
    conn: &Connection,
    conversation_id: ConversationId,
    parent_id: Option<MessageId>,
    child: MessageId,
) -> StoreResult<()> {
    match parent_id {
        Some(parent) => conn.execute(
            "UPDATE messages SET active_child_id = ?2 WHERE id = ?1",
            params![parent, child],
        )?,
        None => conn.execute(
            "UPDATE conversations SET active_root_id = ?2 WHERE id = ?1",
            params![conversation_id, child],
        )?,
    };
    Ok(())
}

// --- exchanges ----------------------------------------------------------------

/// What a generation request adds to the tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Exchange {
    /// A new user message at the end of the active branch (or a new chat).
    Send {
        conversation_id: Option<ConversationId>,
        text: String,
    },
    /// A new version of a user message, with a new reply.
    Edit {
        user_message_id: MessageId,
        text: String,
    },
    /// A new version of a reply to the same user message.
    Regenerate { assistant_message_id: MessageId },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReplyMeta {
    pub model_label: String,
    pub ctx_size: Option<i64>,
    /// The mode chosen in the chat, remembered on the conversation.
    pub chosen_mode: ReasoningMode,
    /// The mode actually sent (`None` if the server does not support modes).
    pub sent_mode: Option<ReasoningMode>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Begun {
    pub conversation: ConversationSummary,
    /// `None` for a regeneration (the user message already exists).
    pub user_message: Option<MessageView>,
    pub assistant_message: MessageView,
}

/// Stores the user message (if any) and an empty `streaming` reply in one
/// transaction and makes them the active branch.
pub fn begin_exchange(
    conn: &Connection,
    exchange: &Exchange,
    meta: &ReplyMeta,
) -> StoreResult<Begun> {
    let tx = begin(conn)?;
    let (conversation_id, user_id, new_user) = match exchange {
        Exchange::Send {
            conversation_id,
            text,
        } => {
            let conversation_id = match conversation_id {
                Some(id) => {
                    conversation(&tx, *id)?;
                    *id
                }
                None => {
                    tx.execute(
                        "INSERT INTO conversations (title, title_source) VALUES (?1, 'auto')",
                        params![title::auto_title(text)],
                    )?;
                    tx.last_insert_rowid()
                }
            };
            let path = active_path(&tx, conversation_id)?;
            let parent = match path.last() {
                Some(&leaf) => {
                    let leaf_view = message(&tx, leaf)?;
                    if leaf_view.role != Role::Assistant {
                        return Err(StoreError::Conflict("branch ends with a user message"));
                    }
                    if leaf_view.status == Status::Streaming {
                        return Err(StoreError::Conflict("reply is still streaming"));
                    }
                    Some(leaf)
                }
                None => None,
            };
            let user = insert_user(&tx, conversation_id, parent, text)?;
            (conversation_id, user, true)
        }
        Exchange::Edit {
            user_message_id,
            text,
        } => {
            let original = message(&tx, *user_message_id)?;
            if original.role != Role::User {
                return Err(StoreError::Conflict("only user messages can be edited"));
            }
            let user = insert_user(&tx, original.conversation_id, original.parent_id, text)?;
            (original.conversation_id, user, true)
        }
        Exchange::Regenerate {
            assistant_message_id,
        } => {
            let original = message(&tx, *assistant_message_id)?;
            let (Role::Assistant, Some(parent)) = (original.role, original.parent_id) else {
                return Err(StoreError::Conflict("only replies can be regenerated"));
            };
            (original.conversation_id, parent, false)
        }
    };
    tx.execute(
        "INSERT INTO messages (conversation_id, parent_id, role, content, status, model_label, ctx_size,
             reasoning_mode)
         VALUES (?1, ?2, 'assistant', '', 'streaming', ?3, ?4, ?5)",
        params![
            conversation_id,
            user_id,
            meta.model_label,
            meta.ctx_size,
            meta.sent_mode.map(ReasoningMode::as_str)
        ],
    )?;
    tx.execute(
        "UPDATE conversations SET reasoning_mode = ?2 WHERE id = ?1",
        params![conversation_id, meta.chosen_mode.as_str()],
    )?;
    let assistant_id = tx.last_insert_rowid();
    focus_in(&tx, conversation_id, assistant_id)?;
    touch(&tx, conversation_id)?;
    let begun = Begun {
        conversation: conversation(&tx, conversation_id)?,
        user_message: if new_user {
            Some(message(&tx, user_id)?)
        } else {
            None
        },
        assistant_message: message(&tx, assistant_id)?,
    };
    tx.commit()?;
    Ok(begun)
}

fn insert_user(
    conn: &Connection,
    conversation_id: ConversationId,
    parent: Option<MessageId>,
    text: &str,
) -> StoreResult<MessageId> {
    conn.execute(
        "INSERT INTO messages (conversation_id, parent_id, role, content, status)
         VALUES (?1, ?2, 'user', ?3, 'complete')",
        params![conversation_id, parent, text],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Selects the path to a newly added leaf (its parent and grandparent were
/// just written or already exist).
fn focus_in(
    conn: &Connection,
    conversation_id: ConversationId,
    leaf: MessageId,
) -> StoreResult<()> {
    let mut current = leaf;
    for _ in 0..2 {
        let parent: Option<MessageId> = conn.query_row(
            "SELECT parent_id FROM messages WHERE id = ?1",
            params![current],
            |row| row.get(0),
        )?;
        point_to(conn, conversation_id, parent, current)?;
        match parent {
            Some(parent) => current = parent,
            None => return Ok(()),
        }
    }
    // The rest of the branch above is already active: a new exchange always
    // continues the active branch or replaces a version on it.
    Ok(())
}

fn touch(conn: &Connection, id: ConversationId) -> StoreResult<()> {
    conn.execute(
        "UPDATE conversations SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
        params![id],
    )?;
    Ok(())
}

/// Periodic save of a growing reply. Only while it is still streaming.
pub fn save_progress(
    conn: &Connection,
    id: MessageId,
    content: &str,
    reasoning: Option<&str>,
) -> StoreResult<()> {
    conn.execute(
        "UPDATE messages SET content = ?2, reasoning = ?3,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1 AND status = 'streaming'",
        params![id, content, reasoning],
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: Status,
    pub content: String,
    pub reasoning: Option<String>,
    pub finish_reason: Option<String>,
    pub error_code: Option<&'static str>,
    pub usage: Option<Usage>,
    pub timings: Timings,
    pub reasoning_ms: Option<i64>,
    pub ttft_ms: Option<i64>,
    pub answer_ms: Option<i64>,
    pub reasoning_budget: Option<i64>,
}

/// Final write of a reply; indexes it for search (leaves `streaming`).
pub fn finish(conn: &Connection, id: MessageId, outcome: &Outcome) -> StoreResult<MessageView> {
    debug_assert_ne!(outcome.status, Status::Streaming);
    let tx = begin(conn)?;
    let usage = outcome.usage.as_ref();
    let changed = tx.execute(
        "UPDATE messages SET content = ?2, reasoning = ?3, status = ?4, finish_reason = ?5,
             error_code = ?6, prompt_tokens = ?7, completion_tokens = ?8, cached_tokens = ?9,
             decode_tps = ?10, reasoning_ms = ?11, ttft_ms = ?12, answer_ms = ?13,
             prompt_tps = ?14, prompt_ms = ?15, prompt_n = ?16, draft_n = ?17,
             draft_accepted = ?18, reasoning_budget = ?19,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1 AND status = 'streaming'",
        params![
            id,
            outcome.content,
            outcome.reasoning,
            outcome.status.as_str(),
            outcome.finish_reason,
            outcome.error_code,
            usage.map(|u| u.prompt_tokens),
            usage.map(|u| u.completion_tokens),
            usage.and_then(|u| u.cached_tokens),
            outcome.timings.decode_tps,
            outcome.reasoning_ms,
            outcome.ttft_ms,
            outcome.answer_ms,
            outcome.timings.prompt_tps,
            outcome.timings.prompt_ms,
            outcome.timings.prompt_n,
            outcome.timings.draft_n,
            outcome.timings.draft_accepted,
            outcome.reasoning_budget,
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::Conflict("reply is not streaming"));
    }
    let view = message(&tx, id)?;
    touch(&tx, view.conversation_id)?;
    tx.commit()?;
    Ok(view)
}

/// History sent to the model for a reply: the branch from the root to the
/// reply's user message, filtered by [`in_context`].
pub fn history_for(conn: &Connection, assistant_id: MessageId) -> StoreResult<Vec<(Role, String)>> {
    let parent = message(conn, assistant_id)?.parent_id;
    chain_to(conn, parent)
}

/// The history an exchange would send, before anything is stored: lets the
/// request be sized (reasoning budget, Р6) and refused without leaving a
/// message behind. Mirrors `begin_exchange` + `history_for`.
pub fn planned_history(conn: &Connection, exchange: &Exchange) -> StoreResult<Vec<(Role, String)>> {
    match exchange {
        Exchange::Send {
            conversation_id,
            text,
        } => {
            let mut history = match conversation_id {
                Some(id) => active_history(conn, *id)?,
                None => Vec::new(),
            };
            history.push((Role::User, text.clone()));
            Ok(history)
        }
        Exchange::Edit {
            user_message_id,
            text,
        } => {
            let parent = message(conn, *user_message_id)?.parent_id;
            let mut history = chain_to(conn, parent)?;
            history.push((Role::User, text.clone()));
            Ok(history)
        }
        Exchange::Regenerate {
            assistant_message_id,
        } => history_for(conn, *assistant_message_id),
    }
}

/// Messages in context from the root down to `last` (inclusive).
fn chain_to(conn: &Connection, last: Option<MessageId>) -> StoreResult<Vec<(Role, String)>> {
    let mut chain = Vec::new();
    let mut current = last;
    while let Some(id) = current {
        if chain.len() as i64 >= MAX_DEPTH {
            return Err(StoreError::Conflict("branch too deep"));
        }
        let view = message(conn, id)?;
        current = view.parent_id;
        if in_context(view.role, view.status, &view.content) {
            chain.push((view.role, view.content));
        }
    }
    chain.reverse();
    Ok(chain)
}

/// History of the active branch for a message that would be sent next
/// (context meter): everything in context on the active branch.
pub fn active_history(conn: &Connection, id: ConversationId) -> StoreResult<Vec<(Role, String)>> {
    let mut statement =
        conn.prepare_cached("SELECT role, status, content FROM messages WHERE id = ?1")?;
    let mut history = Vec::new();
    for message_id in active_path(conn, id)? {
        let (role, status, content) = statement.query_row(params![message_id], |row| {
            Ok((
                Role::parse(&row.get::<_, String>(0)?)?,
                Status::parse(&row.get::<_, String>(1)?)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        if in_context(role, status, &content) {
            history.push((role, content));
        }
    }
    Ok(history)
}

// --- search -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub conversation_id: ConversationId,
    pub title: String,
    /// `None` when the title matched.
    pub message_id: Option<MessageId>,
    pub snippet: Option<String>,
    pub updated_at: String,
}

/// Title matches first, then message matches, newest conversations first.
/// Queries of 3+ characters use the trigram indexes; shorter ones only scan
/// titles (trigram needs three characters).
pub fn search(conn: &Connection, query: &str, limit: usize) -> StoreResult<Vec<SearchHit>> {
    let query = query.trim();
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    if query.chars().count() < 3 {
        return search_titles_short(conn, query, limit);
    }
    let phrase = format!("\"{}\"", query.replace('"', "\"\""));
    let mut hits = Vec::new();
    let mut titles = conn.prepare_cached(
        "SELECT c.id, c.title, c.updated_at FROM conversations_fts f
         JOIN conversations c ON c.id = f.rowid
         WHERE conversations_fts MATCH ?1
         ORDER BY c.updated_at DESC, c.id DESC LIMIT ?2",
    )?;
    for hit in titles.query_map(params![phrase, limit as i64], |row| {
        Ok(SearchHit {
            conversation_id: row.get(0)?,
            title: row.get(1)?,
            message_id: None,
            snippet: None,
            updated_at: row.get(2)?,
        })
    })? {
        hits.push(hit?);
    }
    let remaining = limit.saturating_sub(hits.len());
    if remaining > 0 {
        let mut messages = conn.prepare_cached(
            "SELECT m.conversation_id, c.title, m.id, m.content, c.updated_at
             FROM messages_fts f
             JOIN messages m ON m.id = f.rowid
             JOIN conversations c ON c.id = m.conversation_id
             WHERE messages_fts MATCH ?1
             ORDER BY c.updated_at DESC, m.id DESC LIMIT ?2",
        )?;
        for hit in messages.query_map(params![phrase, remaining as i64], |row| {
            let content: String = row.get(3)?;
            Ok(SearchHit {
                conversation_id: row.get(0)?,
                title: row.get(1)?,
                message_id: Some(row.get(2)?),
                snippet: Some(snippet(&content, query)),
                updated_at: row.get(4)?,
            })
        })? {
            hits.push(hit?);
        }
    }
    Ok(hits)
}

fn search_titles_short(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> StoreResult<Vec<SearchHit>> {
    let needle = fold(query);
    let mut statement = conn.prepare_cached(
        "SELECT id, title, updated_at FROM conversations ORDER BY updated_at DESC, id DESC",
    )?;
    let mut rows = statement.query([])?;
    let mut hits = Vec::new();
    while let Some(row) = rows.next()? {
        let title: String = row.get(1)?;
        if fold(&title).contains(&needle) {
            hits.push(SearchHit {
                conversation_id: row.get(0)?,
                title,
                message_id: None,
                snippet: None,
                updated_at: row.get(2)?,
            });
            if hits.len() >= limit {
                break;
            }
        }
    }
    Ok(hits)
}

/// Case folding that keeps one char per char, so positions stay aligned.
fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

/// About `SNIPPET_CHARS` characters around the first match, on one line.
fn snippet(content: &str, query: &str) -> String {
    let chars: Vec<char> = content.chars().collect();
    let haystack: Vec<char> = chars.iter().copied().map(fold_char).collect();
    let needle: Vec<char> = query.chars().map(fold_char).collect();
    let position = haystack
        .windows(needle.len().max(1))
        .position(|window| window == needle.as_slice())
        .unwrap_or(0);
    let lead = SNIPPET_CHARS / 3;
    let start = position.saturating_sub(lead);
    let end = (start + SNIPPET_CHARS).min(chars.len());
    let mut text: String = chars[start..end]
        .iter()
        .map(|&c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        text.insert(0, '…');
    }
    if end < chars.len() {
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    fn db() -> Connection {
        let mut conn = Connection::open_in_memory().expect("memory");
        conn.pragma_update(None, "foreign_keys", true).expect("fk");
        migrations::apply(&mut conn).expect("migrate");
        conn
    }

    fn meta() -> ReplyMeta {
        ReplyMeta {
            model_label: "Bonsai 8K".into(),
            ctx_size: Some(8192),
            chosen_mode: ReasoningMode::Normal,
            sent_mode: Some(ReasoningMode::Normal),
        }
    }

    fn complete(conn: &Connection, id: MessageId, text: &str) -> MessageView {
        finish(
            conn,
            id,
            &Outcome {
                status: Status::Complete,
                content: text.into(),
                reasoning: None,
                finish_reason: Some("stop".into()),
                error_code: None,
                usage: Some(Usage {
                    prompt_tokens: 10,
                    completion_tokens: 5,
                    cached_tokens: None,
                }),
                timings: Timings {
                    decode_tps: Some(50.0),
                    ..Timings::default()
                },
                reasoning_ms: None,
                ttft_ms: None,
                answer_ms: None,
                reasoning_budget: None,
            },
        )
        .expect("finish")
    }

    fn send(conn: &Connection, conversation: Option<ConversationId>, text: &str) -> Begun {
        begin_exchange(
            conn,
            &Exchange::Send {
                conversation_id: conversation,
                text: text.into(),
            },
            &meta(),
        )
        .expect("send")
    }

    fn texts(conn: &Connection, id: ConversationId) -> Vec<String> {
        branch_page(conn, id, None, 100)
            .expect("page")
            .messages
            .into_iter()
            .map(|m| m.content)
            .collect()
    }

    #[test]
    fn first_send_creates_conversation_with_auto_title_and_streaming_reply() {
        let conn = db();
        let begun = send(&conn, None, "# Привет, **мир**\nещё");
        assert_eq!(begun.conversation.title, "Привет, мир");
        assert!(begun.conversation.title_is_auto);
        assert_eq!(begun.assistant_message.status, Status::Streaming);
        assert_eq!(
            active_path(&conn, begun.conversation.id).expect("path"),
            vec![
                begun.user_message.as_ref().expect("user").id,
                begun.assistant_message.id
            ]
        );
    }

    #[test]
    fn send_while_reply_streams_is_refused() {
        let conn = db();
        let begun = send(&conn, None, "a");
        let result = begin_exchange(
            &conn,
            &Exchange::Send {
                conversation_id: Some(begun.conversation.id),
                text: "b".into(),
            },
            &meta(),
        );
        assert!(matches!(result, Err(StoreError::Conflict(_))));
    }

    #[test]
    fn switching_versions_restores_previous_sub_branch() {
        let conn = db();
        let first = send(&conn, None, "q1");
        let conv = first.conversation.id;
        let q1 = first.user_message.as_ref().expect("user").id;
        complete(&conn, first.assistant_message.id, "a1");
        let second = send(&conn, Some(conv), "q2");
        complete(&conn, second.assistant_message.id, "a2");
        assert_eq!(texts(&conn, conv), ["q1", "a1", "q2", "a2"]);

        // Edit q1 -> new branch q1' / a1'.
        let edited = begin_exchange(
            &conn,
            &Exchange::Edit {
                user_message_id: q1,
                text: "q1'".into(),
            },
            &meta(),
        )
        .expect("edit");
        complete(&conn, edited.assistant_message.id, "a1'");
        assert_eq!(texts(&conn, conv), ["q1'", "a1'"]);
        let edited_user = edited.user_message.expect("user");
        assert_eq!((edited_user.version, edited_user.version_count), (2, 2));
        assert_eq!(edited_user.prev_version_id, Some(q1));

        // Back to version 1: the q2/a2 continuation comes back.
        select_version(&conn, q1).expect("switch");
        assert_eq!(texts(&conn, conv), ["q1", "a1", "q2", "a2"]);
    }

    #[test]
    fn regenerate_adds_reply_version_and_history_skips_failed_replies() {
        let conn = db();
        let first = send(&conn, None, "q1");
        finish(
            &conn,
            first.assistant_message.id,
            &Outcome {
                status: Status::Error,
                content: "partial".into(),
                reasoning: Some("thinking".into()),
                finish_reason: None,
                error_code: Some("CONNECTION_LOST"),
                usage: None,
                timings: Timings::default(),
                reasoning_ms: None,
                ttft_ms: None,
                answer_ms: None,
                reasoning_budget: None,
            },
        )
        .expect("finish");
        let regenerated = begin_exchange(
            &conn,
            &Exchange::Regenerate {
                assistant_message_id: first.assistant_message.id,
            },
            &meta(),
        )
        .expect("regenerate");
        assert!(regenerated.user_message.is_none());
        assert_eq!(regenerated.assistant_message.version, 2);
        assert_eq!(
            history_for(&conn, regenerated.assistant_message.id).expect("history"),
            vec![(Role::User, "q1".to_owned())]
        );
        // The failed reply stays visible as version 1, marked out of context.
        let failed = message(&conn, first.assistant_message.id).expect("failed");
        assert!(!failed.in_context);
        assert_eq!(failed.reasoning.as_deref(), Some("thinking"));
    }

    #[test]
    fn context_rules_follow_the_plan() {
        use Status::*;
        assert!(in_context(Role::User, Complete, ""));
        assert!(in_context(Role::Assistant, Complete, "x"));
        assert!(in_context(Role::Assistant, Cancelled, "x"));
        assert!(in_context(Role::Assistant, Interrupted, "x"));
        assert!(!in_context(Role::Assistant, Cancelled, ""));
        assert!(!in_context(Role::Assistant, Error, "x"));
        assert!(!in_context(Role::Assistant, Streaming, "x"));
    }

    #[test]
    fn triggers_reject_cross_conversation_links_and_parent_changes() {
        let conn = db();
        let a = send(&conn, None, "a");
        let b = send(&conn, None, "b");
        let a_user = a.user_message.expect("user").id;
        let b_user = b.user_message.expect("user").id;
        // Reply in conversation B to a message of A.
        let cross = conn.execute(
            "INSERT INTO messages (conversation_id, parent_id, role, content, status)
             VALUES (?1, ?2, 'assistant', 'x', 'complete')",
            params![b.conversation.id, a_user],
        );
        assert!(cross.is_err());
        // Same roles in a row.
        let same_role = conn.execute(
            "INSERT INTO messages (conversation_id, parent_id, role, content, status)
             VALUES (?1, ?2, 'user', 'x', 'complete')",
            params![a.conversation.id, a_user],
        );
        assert!(same_role.is_err());
        // Root must be a user message.
        let root = conn.execute(
            "INSERT INTO messages (conversation_id, role, content, status)
             VALUES (?1, 'assistant', 'x', 'complete')",
            params![a.conversation.id],
        );
        assert!(root.is_err());
        // Re-parenting (would allow cycles) is forbidden.
        let reparent = conn.execute(
            "UPDATE messages SET parent_id = ?2 WHERE id = ?1",
            params![a.assistant_message.id, b_user],
        );
        assert!(reparent.is_err());
        // Active child must be a direct child; active root a root of the same chat.
        let grandchild = conn.execute(
            "UPDATE messages SET active_child_id = ?2 WHERE id = ?1",
            params![b_user, a.assistant_message.id],
        );
        assert!(grandchild.is_err());
        let foreign_root = conn.execute(
            "UPDATE conversations SET active_root_id = ?2 WHERE id = ?1",
            params![a.conversation.id, b_user],
        );
        assert!(foreign_root.is_err());
    }

    #[test]
    fn delete_removes_everything_and_search_forgets_it() {
        let conn = db();
        let a = send(&conn, None, "удалить этот разговор");
        complete(&conn, a.assistant_message.id, "ответ про удаление");
        let keep = send(&conn, None, "оставить");
        // Title + question + answer.
        assert_eq!(search(&conn, "удал", 10).expect("search").len(), 3);
        delete(&conn, a.conversation.id).expect("delete");
        assert!(search(&conn, "удал", 10).expect("search").is_empty());
        let left: i64 = conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .expect("count");
        assert_eq!(left, 2);
        assert_eq!(
            list(&conn, None, 10).expect("list").items[0].id,
            keep.conversation.id
        );
        assert!(matches!(
            delete(&conn, a.conversation.id),
            Err(StoreError::NotFound)
        ));
    }

    #[test]
    fn streaming_reply_is_indexed_only_when_finished() {
        let conn = db();
        let begun = send(&conn, None, "вопрос");
        save_progress(&conn, begun.assistant_message.id, "растущий ответ", None).expect("save");
        assert!(search(&conn, "растущ", 10).expect("search").is_empty());
        complete(&conn, begun.assistant_message.id, "растущий ответ готов");
        let hits = search(&conn, "РАСТУЩ", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message_id, Some(begun.assistant_message.id));
        assert_eq!(hits[0].snippet.as_deref(), Some("растущий ответ готов"));
        // Progress after the final write is ignored.
        save_progress(&conn, begun.assistant_message.id, "поздно", None).expect("save");
        assert_eq!(
            message(&conn, begun.assistant_message.id)
                .expect("m")
                .content,
            "растущий ответ готов"
        );
    }

    #[test]
    fn crash_recovery_marks_streaming_replies_interrupted_and_indexes_them() {
        let conn = db();
        let begun = send(&conn, None, "q");
        save_progress(&conn, begun.assistant_message.id, "до сбоя", None).expect("save");
        assert_eq!(recover_interrupted(&conn).expect("recover"), 1);
        let view = message(&conn, begun.assistant_message.id).expect("m");
        assert_eq!(
            (view.status, view.content.as_str()),
            (Status::Interrupted, "до сбоя")
        );
        assert!(view.in_context);
        assert_eq!(search(&conn, "до сбоя", 10).expect("s").len(), 1);
        assert_eq!(recover_interrupted(&conn).expect("again"), 0);
    }

    #[test]
    fn search_hit_in_inactive_branch_is_focused() {
        let conn = db();
        let first = send(&conn, None, "q1");
        let conv = first.conversation.id;
        complete(&conn, first.assistant_message.id, "старая ветка уникальное");
        let regenerated = begin_exchange(
            &conn,
            &Exchange::Regenerate {
                assistant_message_id: first.assistant_message.id,
            },
            &meta(),
        )
        .expect("regen");
        complete(&conn, regenerated.assistant_message.id, "новая");
        let hit = search(&conn, "уникальн", 5).expect("search").remove(0);
        let message_id = hit.message_id.expect("message hit");
        assert_eq!(focus(&conn, message_id).expect("focus"), conv);
        assert_eq!(texts(&conn, conv), ["q1", "старая ветка уникальное"]);
    }

    #[test]
    fn short_queries_match_titles_case_insensitively() {
        let conn = db();
        send(&conn, None, "Rust и Tauri");
        send(&conn, None, "другое");
        let hits = search(&conn, "ИТ", 10).expect("search");
        assert!(hits.is_empty());
        let hits = search(&conn, "и ", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Rust и Tauri");
        assert_eq!(search(&conn, "RU", 10).expect("s").len(), 1);
    }

    #[test]
    fn titles_and_quotes_in_queries_are_safe() {
        let conn = db();
        let begun = send(&conn, None, "обычный");
        rename(&conn, begun.conversation.id, "Мой \"особый\" чат").expect("rename");
        let hits = search(&conn, "\"особый\"", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].message_id.is_none());
        assert!(
            !conversation(&conn, begun.conversation.id)
                .expect("c")
                .title_is_auto
        );
        assert!(search(&conn, "\" OR \"", 10).expect("search").is_empty());
    }

    #[test]
    fn list_pages_newest_first() {
        let conn = db();
        let ids: Vec<_> = (0..5)
            .map(|i| send(&conn, None, &format!("chat {i}")).conversation.id)
            .collect();
        // Equal timestamps are possible; order falls back to id.
        let first = list(&conn, None, 2).expect("page 1");
        assert_eq!(first.items.len(), 2);
        let second = list(&conn, first.next_cursor.as_ref(), 2).expect("page 2");
        let third = list(&conn, second.next_cursor.as_ref(), 2).expect("page 3");
        assert!(third.next_cursor.is_none());
        let mut seen: Vec<_> = [first.items, second.items, third.items]
            .concat()
            .into_iter()
            .map(|c| c.id)
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, ids);
    }

    #[test]
    fn branch_page_paginates_from_the_end() {
        let conn = db();
        let mut conv = None;
        for i in 0..5 {
            let begun = send(&conn, conv, &format!("q{i}"));
            conv = Some(begun.conversation.id);
            complete(&conn, begun.assistant_message.id, &format!("a{i}"));
        }
        let conv = conv.expect("conv");
        let last = branch_page(&conn, conv, None, 4).expect("last");
        assert!(last.has_earlier);
        assert_eq!(last.messages[0].content, "q3");
        let earlier = branch_page(&conn, conv, Some(last.messages[0].id), 100).expect("earlier");
        assert!(!earlier.has_earlier);
        assert_eq!(earlier.messages.len(), 6);
    }

    #[test]
    fn snippet_is_bounded_and_marks_cuts() {
        let text = format!("{}НАЙТИ{}", "а ".repeat(200), "б ".repeat(200));
        let s = snippet(&text, "найти");
        assert!(s.starts_with('…') && s.ends_with('…'));
        assert!(s.contains("НАЙТИ"));
        assert!(s.chars().count() <= SNIPPET_CHARS + 2);
    }
}
