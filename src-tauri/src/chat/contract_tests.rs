//! Chat DTOs against the shared JSON contract
//! (`src/shared/ipc/contract.fixture.json`), also checked by the frontend.

use serde_json::Value;

use super::reasoning::ReasoningMode;
use super::service::{ActiveGeneration, ChatEvent, ContextInfo, Opened, ReasoningSupport};
use super::store::{
    Begun, BranchPage, ConversationPage, ConversationSummary, ListCursor, MessageView, Role,
    SearchHit, Status, Usage,
};
use crate::error::{ErrorCode, IpcError};

const FIXTURE: &str = include_str!("../../../src/shared/ipc/contract.fixture.json");

fn fixture(key: &str) -> Value {
    let all: Value = serde_json::from_str(FIXTURE).expect("fixture json");
    all.get(key).cloned().expect("fixture key")
}

fn to_value(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("serialize")
}

const UPDATED: &str = "2026-12-16T10:05:00.000Z";

fn conversation() -> ConversationSummary {
    ConversationSummary {
        id: 3,
        title: "Как устроен поиск".into(),
        title_is_auto: true,
        reasoning_mode: Some(ReasoningMode::Normal),
        created_at: "2026-12-16T10:00:00.000Z".into(),
        updated_at: UPDATED.into(),
    }
}

fn user() -> MessageView {
    MessageView {
        id: 10,
        conversation_id: 3,
        parent_id: None,
        role: Role::User,
        content: "Как устроен поиск?".into(),
        reasoning: None,
        status: Status::Complete,
        finish_reason: None,
        error_code: None,
        model_label: None,
        usage: None,
        ctx_size: None,
        decode_tps: None,
        reasoning_ms: None,
        ttft_ms: None,
        answer_ms: None,
        prompt_tps: None,
        prompt_ms: None,
        prompt_n: None,
        draft_n: None,
        draft_accepted: None,
        reasoning_mode: None,
        reasoning_budget: None,
        created_at: "2026-12-16T10:00:00.000Z".into(),
        version: 2,
        version_count: 2,
        prev_version_id: Some(8),
        next_version_id: None,
        in_context: true,
    }
}

fn reply() -> MessageView {
    MessageView {
        id: 11,
        conversation_id: 3,
        parent_id: Some(10),
        role: Role::Assistant,
        content: "Через **FTS5**.".into(),
        reasoning: Some("Пользователь спрашивает о поиске.".into()),
        status: Status::Complete,
        finish_reason: Some("stop".into()),
        error_code: None,
        model_label: Some("Bonsai 8K".into()),
        usage: Some(Usage {
            prompt_tokens: 82,
            completion_tokens: 40,
            cached_tokens: Some(0),
        }),
        ctx_size: Some(8192),
        decode_tps: Some(51.5),
        reasoning_ms: Some(1200),
        ttft_ms: Some(240),
        answer_ms: Some(1450),
        prompt_tps: Some(610.5),
        prompt_ms: Some(134),
        prompt_n: Some(82),
        draft_n: None,
        draft_accepted: None,
        reasoning_mode: Some(ReasoningMode::Normal),
        reasoning_budget: Some(6058),
        created_at: "2026-12-16T10:00:01.000Z".into(),
        version: 1,
        version_count: 1,
        prev_version_id: None,
        next_version_id: None,
        in_context: true,
    }
}

#[test]
fn history_dtos_match_contract() {
    let page = ConversationPage {
        items: vec![conversation()],
        next_cursor: Some(ListCursor {
            updated_at: UPDATED.into(),
            id: 3,
        }),
    };
    assert_eq!(to_value(page), fixture("chatConversationPage"));

    let hits = vec![
        SearchHit {
            conversation_id: 3,
            title: "Как устроен поиск".into(),
            message_id: None,
            snippet: None,
            updated_at: UPDATED.into(),
        },
        SearchHit {
            conversation_id: 3,
            title: "Как устроен поиск".into(),
            message_id: Some(11),
            snippet: Some("Через **FTS5**.".into()),
            updated_at: UPDATED.into(),
        },
    ];
    assert_eq!(to_value(hits), fixture("chatSearchHits"));

    let opened = Opened {
        conversation: conversation(),
        page: BranchPage {
            messages: vec![user(), reply()],
            has_earlier: false,
        },
        focus_message_id: Some(11),
    };
    assert_eq!(to_value(opened), fixture("chatOpened"));
}

#[test]
fn generation_events_match_contract() {
    let streaming = MessageView {
        content: String::new(),
        reasoning: None,
        status: Status::Streaming,
        finish_reason: None,
        usage: None,
        decode_tps: None,
        reasoning_ms: None,
        in_context: false,
        ..reply()
    };
    let started = ChatEvent::Started {
        request_id: 4,
        begun: Box::new(Begun {
            conversation: conversation(),
            user_message: Some(user()),
            assistant_message: streaming,
        }),
    };
    assert_eq!(to_value(started), fixture("chatStarted"));

    let delta = ChatEvent::Delta {
        request_id: 4,
        seq: 1,
        content: Some("Через ".into()),
        reasoning: None,
    };
    assert_eq!(to_value(delta), fixture("chatDelta"));

    let finished = ChatEvent::Finished {
        request_id: 4,
        message: Some(Box::new(reply())),
        error: None,
    };
    assert_eq!(to_value(finished), fixture("chatFinished"));

    let interrupted = MessageView {
        status: Status::Interrupted,
        finish_reason: None,
        error_code: Some("RUNTIME_STOPPED".into()),
        usage: None,
        decode_tps: None,
        ..reply()
    };
    let failed = ChatEvent::Finished {
        request_id: 4,
        message: Some(Box::new(interrupted)),
        error: Some(IpcError::new(
            ErrorCode::RuntimeStopped,
            "Модель остановлена во время генерации; сохранён полученный текст",
        )),
    };
    assert_eq!(to_value(failed), fixture("chatFinishedError"));

    let active = ActiveGeneration {
        request_id: 4,
        conversation_id: Some(3),
        assistant_message_id: Some(11),
    };
    assert_eq!(to_value(active), fixture("chatActive"));

    let context = ContextInfo {
        limit: Some(8192),
        prompt: Some(87),
        reasoning: Some(ReasoningSupport {
            modes: vec![
                ReasoningMode::Fast,
                ReasoningMode::Normal,
                ReasoningMode::Deep,
            ],
            budget: true,
        }),
    };
    assert_eq!(to_value(context), fixture("chatContext"));
}
