//! OpenAI-compatible chat client for the local llama-server (127.0.0.1
//! only). Contract checked against llama-server `cefef7c` sources:
//! `delta.content` / `delta.reasoning_content`, `finish_reason` on the last
//! choice chunk, a usage chunk with `stream_options.include_usage`, `timings`
//! on the last chunk, HTTP 400 `exceed_context_size_error`, and the server
//! stops the slot when the client closes the connection (our cancel).

use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use serde_json::{Value, json};

use super::sse::{SseError, SseEvent, SseParser};
use super::store::{Role, Usage};
use crate::runtime::profile::{ApiKey, HOST};

/// No data for this long between chunks ends the request. Prompt processing
/// of a long context sends nothing until the first token.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
pub const MAX_SSE_LINE: usize = 1024 * 1024;
/// Limit for the reply text and, separately, the reasoning (checked by the
/// service on the accumulated text: raw SSE is many times larger).
pub const MAX_REPLY_BYTES: usize = 2 * 1024 * 1024;
const MAX_ERROR_BODY: usize = 64 * 1024;
/// `/apply-template` returns the whole prompt; `/tokenize` an id list.
const MAX_COUNT_BODY: usize = 16 * 1024 * 1024;
const COUNT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("connection failed: {0}")]
    Connection(#[source] reqwest::Error),
    #[error("connection closed before the end of the stream")]
    Closed,
    #[error("no data for {} s", IDLE_TIMEOUT.as_secs())]
    Timeout,
    #[error("response too large")]
    TooLarge,
    #[error("invalid response: {0}")]
    Invalid(&'static str),
    #[error("context exceeded")]
    ContextExceeded {
        prompt_tokens: Option<i64>,
        n_ctx: Option<i64>,
    },
    #[error("unauthorized")]
    Unauthorized,
    #[error("server error {status}: {message}")]
    Server { status: u16, message: String },
}

impl From<SseError> for ClientError {
    fn from(error: SseError) -> Self {
        match error {
            SseError::LineTooLong(_) => Self::TooLarge,
            SseError::NotUtf8 => Self::Invalid("stream is not UTF-8"),
        }
    }
}

/// Where and how to reach the server for one request.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub port: u16,
    pub api_key: Option<&'a ApiKey>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamItem {
    Delta {
        content: Option<String>,
        reasoning: Option<String>,
    },
    Finish {
        reason: String,
    },
    Usage {
        usage: Usage,
        decode_tps: Option<f64>,
    },
    /// The stream ended (`[DONE]` or connection closed after data).
    End,
}

#[derive(Debug, Clone)]
pub struct ChatClient {
    client: reqwest::Client,
    /// [`IDLE_TIMEOUT`]; shorter in tests.
    idle_timeout: Duration,
}

pub fn messages_json(history: &[(Role, String)]) -> Value {
    Value::Array(
        history
            .iter()
            .map(|(role, content)| json!({ "role": role.as_str(), "content": content }))
            .collect(),
    )
}

impl ChatClient {
    pub fn new() -> Result<Self, reqwest::Error> {
        crate::tls::install_crypto_provider();
        // No total timeout: a reply may stream for minutes. Idle time between
        // chunks is limited per read instead.
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .build()?;
        Ok(Self {
            client,
            idle_timeout: IDLE_TIMEOUT,
        })
    }

    #[cfg(test)]
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    fn post(
        &self,
        target: Target<'_>,
        path: &'static str,
        body: &Value,
    ) -> reqwest::RequestBuilder {
        let mut request = self
            .client
            .post(format!("http://{HOST}:{}{path}", target.port))
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
        if let Some(key) = target.api_key
            && let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {}", key.expose()))
        {
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        request
    }

    /// Starts a streamed completion. Dropping the returned stream closes the
    /// connection, which makes llama-server stop generating.
    pub async fn stream(
        &self,
        target: Target<'_>,
        history: &[(Role, String)],
    ) -> Result<ChatStream, ClientError> {
        let body = json!({
            "messages": messages_json(history),
            "stream": true,
            "stream_options": { "include_usage": true },
        });
        let response = tokio::time::timeout(
            self.idle_timeout,
            self.post(target, "/v1/chat/completions", &body).send(),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(ClientError::Connection)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(error_from_response(status, response).await);
        }
        Ok(ChatStream {
            response,
            parser: SseParser::new(MAX_SSE_LINE),
            pending: std::collections::VecDeque::new(),
            ended: false,
            idle_timeout: self.idle_timeout,
            deadline: tokio::time::Instant::now() + self.idle_timeout,
        })
    }

    /// `n_ctx` of a server we did not start (external): `/props` without a
    /// key. `None` if the server refuses or does not report it.
    pub async fn props_ctx(&self, port: u16) -> Option<i64> {
        let response = self
            .client
            .get(format!("http://{HOST}:{port}/props"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > MAX_ERROR_BODY * 16 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes).ok()?;
        value
            .pointer("/default_generation_settings/n_ctx")
            .or_else(|| value.get("n_ctx"))
            .and_then(Value::as_i64)
    }

    /// Exact prompt size for `history` (+ generation prompt), as the server
    /// would build it: `/apply-template` then `/tokenize`.
    pub async fn count_prompt(
        &self,
        target: Target<'_>,
        history: &[(Role, String)],
    ) -> Result<i64, ClientError> {
        let template = self
            .post_json(
                target,
                "/apply-template",
                &json!({ "messages": messages_json(history) }),
            )
            .await?;
        let prompt = template
            .get("prompt")
            .and_then(Value::as_str)
            .ok_or(ClientError::Invalid("apply-template without prompt"))?;
        // The templated prompt carries the special tokens as text.
        let tokens = self
            .post_json(
                target,
                "/tokenize",
                &json!({ "content": prompt, "add_special": true, "parse_special": true }),
            )
            .await?;
        let count = tokens
            .get("tokens")
            .and_then(Value::as_array)
            .ok_or(ClientError::Invalid("tokenize without tokens"))?
            .len();
        i64::try_from(count).map_err(|_| ClientError::Invalid("token count"))
    }

    async fn post_json(
        &self,
        target: Target<'_>,
        path: &'static str,
        body: &Value,
    ) -> Result<Value, ClientError> {
        let request = self.post(target, path, body).timeout(COUNT_TIMEOUT).send();
        let mut response = request.await.map_err(ClientError::Connection)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(error_from_response(status, response).await);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(ClientError::Connection)? {
            if bytes.len() + chunk.len() > MAX_COUNT_BODY {
                return Err(ClientError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| ClientError::Invalid("not JSON"))
    }
}

async fn error_from_response(status: u16, mut response: reqwest::Response) -> ClientError {
    let mut bytes = Vec::new();
    while let Ok(Ok(Some(chunk))) =
        tokio::time::timeout(Duration::from_secs(5), response.chunk()).await
    {
        if bytes.len() + chunk.len() > MAX_ERROR_BODY {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    error_from_body(status, &bytes)
}

/// Maps an HTTP error body (`{"error":{code,message,type,...}}`).
pub fn error_from_body(status: u16, body: &[u8]) -> ClientError {
    let value: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let error = value.get("error").unwrap_or(&Value::Null);
    if error.get("type").and_then(Value::as_str) == Some("exceed_context_size_error") {
        return ClientError::ContextExceeded {
            prompt_tokens: error.get("n_prompt_tokens").and_then(Value::as_i64),
            n_ctx: error.get("n_ctx").and_then(Value::as_i64),
        };
    }
    if status == 401 {
        return ClientError::Unauthorized;
    }
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    ClientError::Server { status, message }
}

pub struct ChatStream {
    response: reqwest::Response,
    parser: SseParser,
    pending: std::collections::VecDeque<StreamItem>,
    ended: bool,
    idle_timeout: Duration,
    /// Moves only when bytes arrive. The caller may drop `next()` at any
    /// await (it races batching ticks and saves): a per-call timeout would
    /// restart each time and never fire.
    deadline: tokio::time::Instant,
}

impl ChatStream {
    /// Next item; `End` once, then `None`. Cancel-safe: nothing is lost or
    /// reset if the future is dropped before it completes.
    pub async fn next(&mut self) -> Result<Option<StreamItem>, ClientError> {
        loop {
            if let Some(item) = self.pending.pop_front() {
                if item == StreamItem::End {
                    self.ended = true;
                }
                return Ok(Some(item));
            }
            if self.ended {
                return Ok(None);
            }
            let chunk = tokio::time::timeout_at(self.deadline, self.response.chunk())
                .await
                .map_err(|_| ClientError::Timeout)?
                .map_err(ClientError::Connection)?;
            self.deadline = tokio::time::Instant::now() + self.idle_timeout;
            let Some(chunk) = chunk else {
                // llama-server always ends with `[DONE]`: anything else is a
                // dropped connection (server crash or stop).
                return Err(ClientError::Closed);
            };
            let mut events = Vec::new();
            self.parser.feed(&chunk, &mut events)?;
            for event in events {
                parse_event(&event, &mut self.pending)?;
            }
        }
    }
}

/// Turns one SSE event into stream items.
pub fn parse_event(
    event: &SseEvent,
    out: &mut std::collections::VecDeque<StreamItem>,
) -> Result<(), ClientError> {
    if event.data == "[DONE]" {
        out.push_back(StreamItem::End);
        return Ok(());
    }
    let value: Value =
        serde_json::from_str(&event.data).map_err(|_| ClientError::Invalid("chunk is not JSON"))?;
    if event.event.as_deref() == Some("error") || value.get("error").is_some() {
        return Err(match error_from_body(500, event.data.as_bytes()) {
            ClientError::Server { message, .. } => ClientError::Server {
                status: value
                    .pointer("/error/code")
                    .and_then(Value::as_u64)
                    .and_then(|c| u16::try_from(c).ok())
                    .unwrap_or(500),
                message,
            },
            other => other,
        });
    }
    if let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
    {
        let delta = choice.get("delta");
        let text = |key: &str| {
            delta
                .and_then(|d| d.get(key))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let content = text("content");
        let reasoning = text("reasoning_content");
        if content.is_some() || reasoning.is_some() {
            out.push_back(StreamItem::Delta { content, reasoning });
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            out.push_back(StreamItem::Finish {
                reason: reason.to_owned(),
            });
        }
    }
    if let Some(usage) = value.get("usage").filter(|u| u.is_object()) {
        let number = |pointer: &str| usage.pointer(pointer).and_then(Value::as_i64);
        if let (Some(prompt), Some(completion)) =
            (number("/prompt_tokens"), number("/completion_tokens"))
        {
            out.push_back(StreamItem::Usage {
                usage: Usage {
                    prompt_tokens: prompt,
                    completion_tokens: completion,
                    cached_tokens: number("/prompt_tokens_details/cached_tokens"),
                },
                decode_tps: value
                    .pointer("/timings/predicted_per_second")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn items(data: &str) -> Result<Vec<StreamItem>, ClientError> {
        let mut out = VecDeque::new();
        parse_event(
            &SseEvent {
                event: None,
                data: data.into(),
            },
            &mut out,
        )?;
        Ok(out.into())
    }

    #[test]
    fn parses_reasoning_content_finish_and_usage_chunks() {
        assert_eq!(
            items(r#"{"choices":[{"index":0,"delta":{"reasoning_content":"думаю"}}]}"#)
                .expect("ok"),
            vec![StreamItem::Delta {
                content: None,
                reasoning: Some("думаю".into())
            }]
        );
        assert_eq!(
            items(r#"{"choices":[{"index":0,"delta":{"content":""},"finish_reason":"length"}],"timings":{"predicted_per_second":51.2}}"#)
                .expect("ok"),
            vec![StreamItem::Finish { reason: "length".into() }]
        );
        assert_eq!(
            items(r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":7,"total_tokens":19,"prompt_tokens_details":{"cached_tokens":3}},"timings":{"predicted_per_second":48.5}}"#)
                .expect("ok"),
            vec![StreamItem::Usage {
                usage: Usage {
                    prompt_tokens: 12,
                    completion_tokens: 7,
                    cached_tokens: Some(3)
                },
                decode_tps: Some(48.5)
            }]
        );
        assert_eq!(items("[DONE]").expect("ok"), vec![StreamItem::End]);
    }

    #[test]
    fn in_stream_error_and_garbage_are_errors() {
        assert!(matches!(
            items(r#"{"error":{"code":500,"message":"boom","type":"server_error"}}"#),
            Err(ClientError::Server { status: 500, .. })
        ));
        assert!(matches!(items("not json"), Err(ClientError::Invalid(_))));
    }

    #[test]
    fn context_overflow_body_is_recognised() {
        let body = br#"{"error":{"code":400,"message":"request (9000 tokens) exceeds the available context size (8192 tokens)","type":"exceed_context_size_error","n_prompt_tokens":9000,"n_ctx":8192}}"#;
        assert!(matches!(
            error_from_body(400, body),
            ClientError::ContextExceeded {
                prompt_tokens: Some(9000),
                n_ctx: Some(8192)
            }
        ));
        assert!(matches!(
            error_from_body(
                401,
                br#"{"error":{"code":401,"message":"Invalid API Key"}}"#
            ),
            ClientError::Unauthorized
        ));
    }

    #[test]
    fn history_is_sent_as_role_and_content_only() {
        assert_eq!(
            messages_json(&[(Role::User, "a".into()), (Role::Assistant, "b".into())]),
            json!([{"role":"user","content":"a"},{"role":"assistant","content":"b"}])
        );
    }
}
