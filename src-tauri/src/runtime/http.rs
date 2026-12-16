//! HTTP client for the local runtime only: fixed host 127.0.0.1, no system
//! proxy, no redirects, short timeouts and bounded response bodies.

use std::time::Duration;

use reqwest::header::{ACCESS_CONTROL_ALLOW_ORIGIN, AUTHORIZATION, HeaderValue, ORIGIN};

use super::profile::{ApiKey, HOST};

pub const HEALTH_MAX_BYTES: usize = 64 * 1024;
pub const PROPS_MAX_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct LocalHttp {
    client: reqwest::Client,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub allow_origin: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("запрос не выполнен: {0}")]
    Request(#[from] reqwest::Error),
    #[error("ответ больше {0} байт")]
    TooLarge(usize),
    #[error("недопустимое значение заголовка")]
    InvalidHeader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Ready,
    Loading,
    Unexpected(u16),
    Unreachable,
}

impl LocalHttp {
    pub fn new() -> Result<Self, reqwest::Error> {
        crate::tls::install_crypto_provider();
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(1))
            .timeout(Duration::from_secs(3))
            .build()?;
        Ok(Self { client })
    }

    /// GET `path` on 127.0.0.1:`port`. `path` must be a constant chosen by
    /// the application, never user input.
    pub async fn get(
        &self,
        port: u16,
        path: &'static str,
        api_key: Option<&ApiKey>,
        origin: Option<&'static str>,
        max_bytes: usize,
    ) -> Result<Response, HttpError> {
        let mut request = self.client.get(format!("http://{HOST}:{port}{path}"));
        if let Some(key) = api_key {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", key.expose()))
                .map_err(|_| HttpError::InvalidHeader)?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(origin) = origin {
            request = request.header(ORIGIN, origin);
        }
        let mut response = request.send().await?;
        if response
            .content_length()
            .is_some_and(|len| len > max_bytes as u64)
        {
            return Err(HttpError::TooLarge(max_bytes));
        }
        let status = response.status().as_u16();
        let allow_origin = response
            .headers()
            .get(ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > max_bytes {
                return Err(HttpError::TooLarge(max_bytes));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Response {
            status,
            body,
            allow_origin,
        })
    }

    /// `/health` is public in llama-server; the key is never sent with it.
    pub async fn health(&self, port: u16) -> Health {
        match self
            .get(port, "/health", None, None, HEALTH_MAX_BYTES)
            .await
        {
            Ok(response) if response.status == 200 && is_ok_status(&response.body) => Health::Ready,
            Ok(response) if response.status == 503 => Health::Loading,
            Ok(response) => Health::Unexpected(response.status),
            Err(_) => Health::Unreachable,
        }
    }
}

fn is_ok_status(body: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("status").and_then(|s| s.as_str()).map(|s| s == "ok"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Serves one canned response per connection, `count` times.
    fn serve(responses: Vec<String>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0_u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        port
    }

    fn reply(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn classifies_health_answers() {
        let http = LocalHttp::new().expect("client");
        let port = serve(vec![
            reply("200 OK", "", r#"{"status":"ok"}"#),
            reply(
                "503 Service Unavailable",
                "",
                r#"{"error":"Loading model"}"#,
            ),
            reply("200 OK", "", "not json"),
        ]);
        assert_eq!(http.health(port).await, Health::Ready);
        assert_eq!(http.health(port).await, Health::Loading);
        assert_eq!(http.health(port).await, Health::Unexpected(200));
        let closed = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("a")
            .port();
        assert_eq!(http.health(closed).await, Health::Unreachable);
    }

    #[tokio::test]
    async fn does_not_follow_redirects() {
        let http = LocalHttp::new().expect("client");
        let port = serve(vec![reply(
            "302 Found",
            "Location: http://example.com/\r\n",
            "",
        )]);
        let response = http
            .get(port, "/health", None, None, 1024)
            .await
            .expect("response");
        assert_eq!(response.status, 302);
    }

    #[tokio::test]
    async fn rejects_oversized_bodies() {
        let http = LocalHttp::new().expect("client");
        let big = "x".repeat(2048);
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{big}\r\n0\r\n\r\n",
            big.len()
        );
        let port = serve(vec![reply("200 OK", "", &big), chunked]);
        assert!(matches!(
            http.get(port, "/props", None, None, 1024).await,
            Err(HttpError::TooLarge(1024))
        ));
        assert!(matches!(
            http.get(port, "/props", None, None, 1024).await,
            Err(HttpError::TooLarge(1024))
        ));
    }
}
