//! HTTP client for updates (ADR 0002, section 1): no proxy, no automatic
//! redirects, exact host and port, the token only for this repository's
//! release API, hard body limits checked before a chunk is kept, cancel.
//! Logs carry only the host and status, never the token or signed URLs.

use std::time::Duration;

use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, LOCATION, USER_AGENT};
use reqwest::{StatusCode, Url};
use tokio::sync::watch;

use super::token::Token;
use super::{REPOSITORY, UpdateError, UpdateErrorCode};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const API_TIMEOUT: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const AGENT: &str = "local-ai-updater";
const API_VERSION: &str = "2022-11-28";
/// Header in which GitHub reports the expiry of the token used.
const TOKEN_EXPIRY: &str = "github-authentication-token-expiration";

/// Where requests may go. Production uses [`Policy::github`]; the local
/// variant exists only for tests.
#[derive(Debug, Clone)]
pub struct Policy {
    scheme: &'static str,
    port: u16,
    api_host: String,
    /// Hosts GitHub redirects asset downloads to (temporary signed URLs).
    asset_hosts: Vec<String>,
}

impl Policy {
    pub fn github() -> Self {
        Self {
            scheme: "https",
            port: 443,
            api_host: "api.github.com".to_owned(),
            asset_hosts: vec![
                "release-assets.githubusercontent.com".to_owned(),
                "objects.githubusercontent.com".to_owned(),
            ],
        }
    }

    /// Plain HTTP on 127.0.0.1: tests only.
    #[cfg(test)]
    pub fn local(port: u16) -> Self {
        Self {
            scheme: "http",
            port,
            api_host: "127.0.0.1".to_owned(),
            asset_hosts: vec!["localhost".to_owned()],
        }
    }

    pub fn api_base(&self) -> String {
        match self.port {
            443 if self.scheme == "https" => format!("{}://{}", self.scheme, self.api_host),
            port => format!("{}://{}:{port}", self.scheme, self.api_host),
        }
    }

    fn allows(&self, url: &Url, hosts: &[&str]) -> bool {
        url.scheme() == self.scheme
            && url.username().is_empty()
            && url.password().is_none()
            && url.port_or_known_default() == Some(self.port)
            && url.host_str().is_some_and(|host| hosts.contains(&host))
    }

    fn allows_api(&self, url: &Url) -> bool {
        self.allows(url, &[self.api_host.as_str()])
    }

    fn allows_asset_redirect(&self, url: &Url) -> bool {
        let hosts: Vec<&str> = self.asset_hosts.iter().map(String::as_str).collect();
        self.allows(url, &hosts)
    }

    /// The single place that decides whether the token may be attached.
    fn token_allowed(&self, url: &Url) -> bool {
        self.allows_api(url)
            && url
                .path()
                .starts_with(&format!("/repos/{REPOSITORY}/releases/"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiResponse {
    pub body: Vec<u8>,
    /// Expiry as reported by GitHub for the token used, if it sent one.
    pub token_expiry: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpdateHttp {
    client: reqwest::Client,
    policy: Policy,
}

fn error(code: UpdateErrorCode, message: impl Into<String>) -> UpdateError {
    UpdateError::new(code, message)
}

fn transport(error_: &reqwest::Error) -> UpdateError {
    if error_.is_connect() || error_.is_timeout() {
        error(
            UpdateErrorCode::Offline,
            "Нет соединения с GitHub; приложение работает без проверки обновлений",
        )
    } else {
        error(
            UpdateErrorCode::DownloadFailed,
            "Соединение с GitHub прервано",
        )
    }
}

impl UpdateHttp {
    pub fn new(policy: Policy) -> Result<Self, UpdateError> {
        crate::tls::install_crypto_provider();
        let client = reqwest::Client::builder()
            .no_proxy()
            .https_only(policy.scheme == "https")
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|e| error(UpdateErrorCode::Internal, format!("HTTP-клиент: {e}")))?;
        Ok(Self { client, policy })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    fn headers(
        &self,
        url: &Url,
        token: Option<&Token>,
        accept: &'static str,
    ) -> Result<HeaderMap, UpdateError> {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(AGENT));
        headers.insert(ACCEPT, HeaderValue::from_static(accept));
        if self.policy.allows_api(url) {
            headers.insert(
                "x-github-api-version",
                HeaderValue::from_static(API_VERSION),
            );
        }
        if let Some(token) = token
            && self.policy.token_allowed(url)
        {
            let mut value =
                HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|_| {
                    error(
                        UpdateErrorCode::TokenInvalid,
                        "Токен содержит недопустимые символы",
                    )
                })?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        Ok(headers)
    }

    fn api_url(&self, path: &str) -> Result<Url, UpdateError> {
        let url = Url::parse(&format!("{}{path}", self.policy.api_base()))
            .map_err(|_| error(UpdateErrorCode::Internal, "Неверный адрес API"))?;
        if !self.policy.allows_api(&url) {
            return Err(error(
                UpdateErrorCode::Internal,
                "Адрес API вне разрешённых",
            ));
        }
        Ok(url)
    }

    /// `GET` a JSON document of this repository's release API.
    pub async fn api_json(
        &self,
        path: &str,
        token: &Token,
        max_bytes: usize,
    ) -> Result<ApiResponse, UpdateError> {
        let url = self.api_url(path)?;
        let headers = self.headers(&url, Some(token), "application/vnd.github+json")?;
        let response = self
            .client
            .get(url.clone())
            .headers(headers)
            .timeout(API_TIMEOUT)
            .send()
            .await
            .map_err(|e| transport(&e))?;
        log_response(&url, response.status());
        check_status(&response)?;
        if response.status().is_redirection() {
            return Err(error(
                UpdateErrorCode::RedirectRejected,
                "GitHub API ответил перенаправлением",
            ));
        }
        let token_expiry = response
            .headers()
            .get(TOKEN_EXPIRY)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let (_keep, never) = watch::channel(false);
        let body = read_limited(response, max_bytes, never, &mut |_, _| {}).await?;
        Ok(ApiResponse { body, token_expiry })
    }

    /// Downloads a release asset by its API URL. GitHub answers with one
    /// redirect to a temporary signed URL, which is requested without the
    /// token; a second redirect or any other host is refused.
    pub async fn asset(
        &self,
        api_url: &str,
        token: &Token,
        max_bytes: usize,
        cancel: watch::Receiver<bool>,
        progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
    ) -> Result<Vec<u8>, UpdateError> {
        let url = Url::parse(api_url)
            .map_err(|_| error(UpdateErrorCode::AssetMismatch, "Неверный адрес файла"))?;
        if !self.policy.token_allowed(&url) {
            return Err(error(
                UpdateErrorCode::AssetMismatch,
                "Файл не из API релизов этого репозитория",
            ));
        }
        let download = async {
            let headers = self.headers(&url, Some(token), "application/octet-stream")?;
            let first = self
                .client
                .get(url.clone())
                .headers(headers)
                .send()
                .await
                .map_err(|e| transport(&e))?;
            log_response(&url, first.status());
            check_status(&first)?;
            let response = if first.status().is_redirection() {
                let target = first
                    .headers()
                    .get(LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| url.join(v).ok())
                    .ok_or_else(|| {
                        error(
                            UpdateErrorCode::RedirectRejected,
                            "Перенаправление без адреса",
                        )
                    })?;
                if !self.policy.allows_asset_redirect(&target) {
                    tracing::warn!(
                        host = target.host_str().unwrap_or("?"),
                        "update redirect rejected"
                    );
                    return Err(error(
                        UpdateErrorCode::RedirectRejected,
                        "Перенаправление на неразрешённый адрес",
                    ));
                }
                // A fresh request: no token and nothing else from the first one.
                let headers = self.headers(&target, None, "application/octet-stream")?;
                let second = self
                    .client
                    .get(target.clone())
                    .headers(headers)
                    .send()
                    .await
                    .map_err(|e| transport(&e))?;
                log_response(&target, second.status());
                if second.status().is_redirection() {
                    return Err(error(
                        UpdateErrorCode::RedirectRejected,
                        "Второе перенаправление запрещено",
                    ));
                }
                check_status(&second)?;
                second
            } else {
                first
            };
            read_limited(response, max_bytes, cancel, progress).await
        };
        tokio::time::timeout(DOWNLOAD_TIMEOUT, download)
            .await
            .map_err(|_| {
                error(
                    UpdateErrorCode::DownloadFailed,
                    "Загрузка не завершилась за 10 минут",
                )
            })?
    }
}

/// Only host, path and status are logged: never the query of a signed URL.
fn log_response(url: &Url, status: StatusCode) {
    tracing::info!(
        host = url.host_str().unwrap_or("?"),
        status = status.as_u16(),
        "update request"
    );
}

fn check_status(response: &reqwest::Response) -> Result<(), UpdateError> {
    let status = response.status();
    if status.is_success() || status.is_redirection() {
        return Ok(());
    }
    let rate_limited = status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN
            && response
                .headers()
                .get("x-ratelimit-remaining")
                .and_then(|v| v.to_str().ok())
                == Some("0"));
    Err(match status {
        _ if rate_limited => error(
            UpdateErrorCode::RateLimited,
            "GitHub временно ограничил запросы; проверка будет позже",
        ),
        StatusCode::UNAUTHORIZED => error(
            UpdateErrorCode::TokenInvalid,
            "Токен недействителен или отозван",
        ),
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => error(
            UpdateErrorCode::TokenForbidden,
            "Нет доступа к релизам: у токена нет права Contents: Read на репозиторий или релизов ещё нет",
        ),
        _ => error(
            UpdateErrorCode::HttpError,
            format!("GitHub ответил {}", status.as_u16()),
        ),
    })
}

/// Reads the body, refusing it as soon as the declared or received size
/// would exceed `max_bytes` (checked before a chunk is appended), stopping
/// on cancel and when no data arrives for [`IDLE_TIMEOUT`].
async fn read_limited(
    mut response: reqwest::Response,
    max_bytes: usize,
    mut cancel: watch::Receiver<bool>,
    progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
) -> Result<Vec<u8>, UpdateError> {
    let too_large = || {
        error(
            UpdateErrorCode::TooLarge,
            format!("Ответ больше {max_bytes} байт"),
        )
    };
    let total = response.content_length();
    if total.is_some_and(|len| len > max_bytes as u64) {
        return Err(too_large());
    }
    let mut body = Vec::with_capacity(total.map_or(0, |len| len as usize));
    // A dropped sender can no longer cancel; stop watching it instead of spinning.
    let mut cancellable = true;
    loop {
        if *cancel.borrow() {
            return Err(error(UpdateErrorCode::Cancelled, "Загрузка отменена"));
        }
        let chunk = tokio::select! {
            changed = cancel.changed(), if cancellable => {
                cancellable = changed.is_ok();
                continue;
            }
            chunk = tokio::time::timeout(IDLE_TIMEOUT, response.chunk()) => chunk,
        };
        let chunk = chunk
            .map_err(|_| {
                error(
                    UpdateErrorCode::DownloadFailed,
                    "Данные не поступали 30 секунд",
                )
            })?
            .map_err(|e| transport(&e))?;
        let Some(chunk) = chunk else { break };
        if body.len() + chunk.len() > max_bytes {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
        progress(body.len() as u64, total);
    }
    Ok(body)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::updater::token::tests::test_token;

    /// Serves canned responses in order and records each request head.
    pub fn serve(responses: Vec<Vec<u8>>) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        (port, serve_on(listener, responses))
    }

    pub fn serve_on(listener: TcpListener, responses: Vec<Vec<u8>>) -> Arc<Mutex<Vec<String>>> {
        serve_holding_last(listener, responses, Duration::ZERO)
    }

    /// Like [`serve_on`], but keeps the last connection open for `hold`
    /// after writing, like a server that stops sending mid-body.
    pub fn serve_holding_last(
        listener: TcpListener,
        responses: Vec<Vec<u8>>,
        hold: Duration,
    ) -> Arc<Mutex<Vec<String>>> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            let mut last = None;
            for response in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = vec![0_u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                if let Ok(mut log) = log.lock() {
                    log.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                }
                let _ = stream.write_all(&response);
                last = Some(stream);
            }
            std::thread::sleep(hold);
            drop(last);
        });
        seen
    }

    pub fn reply(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn client(port: u16) -> UpdateHttp {
        UpdateHttp::new(Policy::local(port)).expect("client")
    }

    fn no_cancel() -> watch::Receiver<bool> {
        watch::channel(false).1
    }

    const LATEST: &str = "/repos/JmeTruffle/local-ai/releases/latest";

    #[test]
    fn production_policy_is_exact() {
        let policy = Policy::github();
        let ok = |s: &str| policy.allows_api(&Url::parse(s).expect("url"));
        assert!(ok(
            "https://api.github.com/repos/JmeTruffle/local-ai/releases/latest"
        ));
        assert!(ok("https://api.github.com:443/x"));
        assert!(!ok("http://api.github.com/x"));
        assert!(!ok("https://api.github.com:8443/x"));
        assert!(!ok("https://evil.api.github.com/x"));
        assert!(!ok("https://api.github.com.evil.com/x"));
        assert!(!ok("https://user:pass@api.github.com/x"));
        let redirect = |s: &str| policy.allows_asset_redirect(&Url::parse(s).expect("url"));
        assert!(redirect(
            "https://release-assets.githubusercontent.com/a?sig=1"
        ));
        assert!(!redirect("https://api.github.com/a"));
        assert!(!redirect("http://release-assets.githubusercontent.com/a"));
        assert!(!redirect("https://githubusercontent.com.evil.org/a"));
    }

    #[test]
    fn token_goes_only_to_this_repositorys_release_api() {
        let policy = Policy::github();
        let allowed = |s: &str| policy.token_allowed(&Url::parse(s).expect("url"));
        assert!(allowed(
            "https://api.github.com/repos/JmeTruffle/local-ai/releases/latest"
        ));
        assert!(allowed(
            "https://api.github.com/repos/JmeTruffle/local-ai/releases/assets/1"
        ));
        assert!(!allowed(
            "https://api.github.com/repos/JmeTruffle/other/releases/latest"
        ));
        assert!(!allowed("https://api.github.com/user"));
        assert!(!allowed(
            "https://release-assets.githubusercontent.com/repos/JmeTruffle/local-ai/releases/1"
        ));
    }

    #[tokio::test]
    async fn api_request_carries_token_and_reports_expiry() {
        let (port, seen) = serve(vec![reply(
            "200 OK",
            "github-authentication-token-expiration: 2027-12-01 00:00:00 UTC\r\n",
            b"{}",
        )]);
        let response = client(port)
            .api_json(LATEST, &test_token(), 1024)
            .await
            .expect("ok");
        assert_eq!(response.body, b"{}");
        assert_eq!(
            response.token_expiry.as_deref(),
            Some("2027-12-01 00:00:00 UTC")
        );
        let head = seen.lock().expect("log")[0].to_lowercase();
        assert!(head.contains("authorization: bearer github_pat_"), "{head}");
    }

    #[tokio::test]
    async fn statuses_map_to_reasons() {
        let cases = [
            (
                reply("401 Unauthorized", "", b""),
                UpdateErrorCode::TokenInvalid,
            ),
            (
                reply("403 Forbidden", "", b""),
                UpdateErrorCode::TokenForbidden,
            ),
            (
                reply("404 Not Found", "", b""),
                UpdateErrorCode::TokenForbidden,
            ),
            (
                reply("403 Forbidden", "x-ratelimit-remaining: 0\r\n", b""),
                UpdateErrorCode::RateLimited,
            ),
            (
                reply("429 Too Many Requests", "", b""),
                UpdateErrorCode::RateLimited,
            ),
            (
                reply("500 Internal Server Error", "", b""),
                UpdateErrorCode::HttpError,
            ),
            (
                reply("302 Found", "Location: http://127.0.0.1/x\r\n", b""),
                UpdateErrorCode::RedirectRejected,
            ),
        ];
        for (response, expected) in cases {
            let (port, _) = serve(vec![response]);
            let error = client(port)
                .api_json(LATEST, &test_token(), 1024)
                .await
                .expect_err("fail");
            assert_eq!(error.code, expected);
        }
    }

    #[tokio::test]
    async fn offline_is_reported_as_offline() {
        let closed = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("a")
            .port();
        let error = client(closed)
            .api_json(LATEST, &test_token(), 1024)
            .await
            .expect_err("offline");
        assert_eq!(error.code, UpdateErrorCode::Offline);
    }

    #[tokio::test]
    async fn bodies_over_the_limit_are_refused() {
        let declared = reply("200 OK", "", &[b'x'; 2048]);
        let big = vec![b'x'; 2048];
        let mut chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",
            big.len()
        )
        .into_bytes();
        chunked.extend_from_slice(&big);
        chunked.extend_from_slice(b"\r\n0\r\n\r\n");
        let (port, _) = serve(vec![declared, chunked]);
        for _ in 0..2 {
            let error = client(port)
                .api_json(LATEST, &test_token(), 1024)
                .await
                .expect_err("big");
            assert_eq!(error.code, UpdateErrorCode::TooLarge);
        }
    }

    const ASSET: &str = "/repos/JmeTruffle/local-ai/releases/assets/10";

    /// The test policy allows a redirect from 127.0.0.1 to "localhost" on the same port.
    fn redirect_to_localhost(port: u16, path: &str) -> Vec<u8> {
        reply(
            "302 Found",
            &format!("Location: http://localhost:{port}{path}\r\n"),
            b"",
        )
    }

    async fn download(port: u16, cancel: watch::Receiver<bool>) -> Result<Vec<u8>, UpdateError> {
        let url = format!("http://127.0.0.1:{port}{ASSET}");
        let mut progress = |_: u64, _: Option<u64>| {};
        client(port)
            .asset(&url, &test_token(), 1024, cancel, &mut progress)
            .await
    }

    #[tokio::test]
    async fn asset_redirect_drops_the_token_and_allows_one_hop() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let seen = serve_on(
            listener,
            vec![
                redirect_to_localhost(port, "/signed?sig=secret"),
                reply("200 OK", "", b"installer"),
            ],
        );
        assert_eq!(
            download(port, no_cancel()).await.expect("downloaded"),
            b"installer"
        );
        let seen = seen.lock().expect("log");
        assert!(
            seen[0]
                .to_lowercase()
                .contains("authorization: bearer github_pat_"),
            "{}",
            seen[0]
        );
        assert!(seen[1].starts_with("GET /signed?sig=secret"), "{}", seen[1]);
        assert!(
            !seen[1].to_lowercase().contains("authorization"),
            "{}",
            seen[1]
        );
    }

    #[tokio::test]
    async fn asset_second_redirect_and_foreign_targets_are_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        serve_on(
            listener,
            vec![
                redirect_to_localhost(port, "/a"),
                redirect_to_localhost(port, "/b"),
            ],
        );
        let error = download(port, no_cancel()).await.expect_err("second hop");
        assert_eq!(error.code, UpdateErrorCode::RedirectRejected);

        let other = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("a")
            .port();
        let (port, seen) = serve(vec![redirect_to_localhost(other, "/x")]);
        let error = download(port, no_cancel()).await.expect_err("other port");
        assert_eq!(error.code, UpdateErrorCode::RedirectRejected);
        assert_eq!(seen.lock().expect("log").len(), 1);

        let url = format!("http://127.0.0.1:{port}/repos/JmeTruffle/other/releases/assets/1");
        let mut progress = |_: u64, _: Option<u64>| {};
        let error = client(port)
            .asset(&url, &test_token(), 1024, no_cancel(), &mut progress)
            .await
            .expect_err("foreign repository");
        assert_eq!(error.code, UpdateErrorCode::AssetMismatch);
    }

    #[tokio::test]
    async fn asset_download_stops_on_cancel() {
        let (port, _) = serve(vec![reply("200 OK", "", &[b'x'; 512])]);
        let (cancel, cancelled) = watch::channel(false);
        let url = format!("http://127.0.0.1:{port}{ASSET}");
        let mut progress = |_: u64, _: Option<u64>| {
            let _ = cancel.send(true);
        };
        let error = client(port)
            .asset(&url, &test_token(), 1024, cancelled, &mut progress)
            .await
            .expect_err("cancelled");
        assert_eq!(error.code, UpdateErrorCode::Cancelled);
    }
}
