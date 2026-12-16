//! Update service (ADR 0002, sections 3–5): state machine for check,
//! download and installation, the schedule, and the safe installation order.
//! One operation runs at a time: a repeated or parallel call returns the
//! current status instead of starting a second one. The mutex is never held
//! across an `.await`.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use semver::Version;
use serde::Serialize;
use tokio::sync::watch;

use super::gate::{MaintenanceGate, Refusal};
use super::github::{self, Asset, TARGET};
use super::http::{Policy, UpdateHttp};
use super::token::{Token, TokenStore};
use super::{
    INSTALLER_MAX_BYTES, MANIFEST_MAX_BYTES, RELEASE_MAX_BYTES, REPOSITORY, UpdateError,
    UpdateErrorCode, signature,
};
use crate::error::{ErrorCode, IpcError};
use crate::runtime::supervisor::{RuntimeState, Supervisor};
use crate::state::AppState;
use crate::storage::settings::{
    self, UPDATER_AUTO_CHECK_KEY, UPDATER_AUTO_INSTALL_KEY, UPDATER_LAST_CHECK_KEY,
};

/// Delay of the first scheduled check after start (ADR 0002, section 4).
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
/// Automatic checks run at most once per this interval.
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// How often the schedule looks at its conditions; no network on its own.
const SCHEDULE_TICK: Duration = Duration::from_secs(60 * 60);
const MANUAL_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const STOP_POLL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PostponeReason {
    /// A model start or another task is running.
    ActiveTasks,
    /// The owned model server did not confirm termination in time.
    RuntimeStopUnconfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate {
        checked_at: u64,
    },
    Available,
    Downloading {
        received: u64,
        total: Option<u64>,
    },
    Ready,
    Installing,
    Postponed {
        reason: PostponeReason,
    },
    Failed {
        code: UpdateErrorCode,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
    pub published_at: Option<String>,
}

/// Everything the "Обновления" screen shows. Never carries the token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub seq: u64,
    pub current_version: String,
    pub state: UpdateState,
    /// The newer release found by the last check, if any.
    pub update: Option<UpdateInfo>,
    /// The installer is downloaded and its signature verified.
    pub downloaded: bool,
    pub auto_check: bool,
    pub auto_install: bool,
    pub token_saved: bool,
    /// Expiry as GitHub reported it for the token; never computed locally.
    pub token_expires_at: Option<String>,
    pub last_check_at: Option<u64>,
    /// The runtime and database were closed for an installation that failed.
    pub restart_required: bool,
}

/// The parts of the runtime supervisor the installation needs.
pub trait RuntimeControl: Send + Sync + 'static {
    /// `None` if the supervisor cannot be reached.
    fn state(&self) -> impl Future<Output = Option<RuntimeState>> + Send;
    fn stop(&self) -> impl Future<Output = ()> + Send;
    /// Forgets an external server; its process is never touched.
    fn disconnect(&self) -> impl Future<Output = ()> + Send;
    /// Irreversible: refuses new starts for the rest of the process.
    fn shutdown(&self, timeout: Duration) -> impl Future<Output = bool> + Send;
}

impl RuntimeControl for Supervisor {
    async fn state(&self) -> Option<RuntimeState> {
        self.snapshot().await.ok().map(|snapshot| snapshot.state)
    }

    async fn stop(&self) {
        if let Err(error) = Supervisor::stop(self).await {
            tracing::warn!(%error, "runtime stop for update was refused");
        }
    }

    async fn disconnect(&self) {
        if let Err(error) = Supervisor::disconnect(self).await {
            tracing::warn!(%error, "external server disconnect for update was refused");
        }
    }

    async fn shutdown(&self, timeout: Duration) -> bool {
        Supervisor::shutdown(self, timeout).await
    }
}

/// Runs the signed installer. Blocking; on Windows a successful call does
/// not return because the application exits for the installer.
pub trait Installer: Send + Sync + 'static {
    fn install(&self, manifest: serde_json::Value, bytes: &[u8]) -> Result<(), UpdateError>;
}

pub struct ServiceConfig {
    pub current_version: Version,
    /// Base64 minisign public key from `plugins.updater.pubkey`.
    pub pubkey: String,
    pub policy: Policy,
    pub stop_timeout: Duration,
}

pub type EmitFn = Arc<dyn Fn(UpdateStatus) + Send + Sync>;

/// Who started an installation; an automatic one never stops a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    User,
    Auto,
}

#[derive(Debug, Clone)]
struct Offer {
    info: UpdateInfo,
    version: Version,
    installer: Asset,
    manifest: serde_json::Value,
    signature: String,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    state: Option<UpdateState>,
    offer: Option<Offer>,
    bytes: Option<Arc<Vec<u8>>>,
    cancel: Option<watch::Sender<bool>>,
    token_saved: bool,
    token_expires_at: Option<String>,
    auto_check: bool,
    auto_install: bool,
    last_check_at: Option<u64>,
    last_manual_check: Option<Instant>,
    restart_required: bool,
}

impl Inner {
    fn state(&self) -> &UpdateState {
        self.state.as_ref().unwrap_or(&UpdateState::Idle)
    }

    fn busy(&self) -> bool {
        matches!(
            self.state(),
            UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing
        ) || self.restart_required
    }
}

pub struct UpdateService<R, I> {
    config: ServiceConfig,
    http: UpdateHttp,
    tokens: Arc<dyn TokenStore>,
    gate: Arc<MaintenanceGate>,
    runtime: Option<R>,
    installer: Arc<I>,
    app: Arc<AppState>,
    emit: EmitFn,
    inner: Mutex<Inner>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether an automatic check is due.
pub fn check_due(last_check_at: Option<u64>, now: u64) -> bool {
    last_check_at.is_none_or(|last| now.saturating_sub(last) >= CHECK_INTERVAL_SECS || last > now)
}

fn failed(error: UpdateError) -> UpdateState {
    UpdateState::Failed {
        code: error.code,
        message: error.message,
    }
}

fn internal(message: &str) -> UpdateError {
    UpdateError::new(UpdateErrorCode::Internal, message)
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, UpdateError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| internal("Внутренняя ошибка фоновой задачи"))
}

impl<R: RuntimeControl, I: Installer> UpdateService<R, I> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: ServiceConfig,
        tokens: Arc<dyn TokenStore>,
        gate: Arc<MaintenanceGate>,
        runtime: Option<R>,
        installer: I,
        app: Arc<AppState>,
        emit: EmitFn,
    ) -> Result<Arc<Self>, UpdateError> {
        let http = UpdateHttp::new(config.policy.clone())?;
        Ok(Arc::new(Self {
            config,
            http,
            tokens,
            gate,
            runtime,
            installer: Arc::new(installer),
            app,
            emit,
            inner: Mutex::new(Inner {
                auto_check: true,
                ..Inner::default()
            }),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn status_of(&self, inner: &Inner) -> UpdateStatus {
        UpdateStatus {
            seq: inner.seq,
            current_version: self.config.current_version.to_string(),
            state: inner.state().clone(),
            update: inner.offer.as_ref().map(|offer| offer.info.clone()),
            downloaded: inner.bytes.is_some(),
            auto_check: inner.auto_check,
            auto_install: inner.auto_install,
            token_saved: inner.token_saved,
            token_expires_at: inner.token_expires_at.clone(),
            last_check_at: inner.last_check_at,
            restart_required: inner.restart_required,
        }
    }

    pub fn status(&self) -> UpdateStatus {
        self.status_of(&self.lock())
    }

    /// Applies a change and publishes the new status.
    fn change(&self, f: impl FnOnce(&mut Inner)) -> UpdateStatus {
        let status = {
            let mut inner = self.lock();
            f(&mut inner);
            inner.seq += 1;
            self.status_of(&inner)
        };
        (self.emit)(status.clone());
        status
    }

    fn set_state(&self, state: UpdateState) -> UpdateStatus {
        self.change(|inner| inner.state = Some(state))
    }

    /// Reads stored preferences and whether a token is saved. Errors leave
    /// the defaults (auto-check on, auto-install off).
    pub async fn load(&self) {
        let app = Arc::clone(&self.app);
        let stored = blocking(move || {
            app.storage().map(|storage| {
                storage.with_conn(|conn| {
                    Ok((
                        settings::get_flag(conn, UPDATER_AUTO_CHECK_KEY, true)?,
                        settings::get_flag(conn, UPDATER_AUTO_INSTALL_KEY, false)?,
                        settings::get_value(conn, UPDATER_LAST_CHECK_KEY)?
                            .and_then(|v| v.parse().ok()),
                    ))
                })
            })
        })
        .await;
        let tokens = Arc::clone(&self.tokens);
        let token_saved = blocking(move || tokens.load()).await;
        self.change(|inner| {
            match stored {
                Ok(Some(Ok((auto_check, auto_install, last)))) => {
                    inner.auto_check = auto_check;
                    inner.auto_install = auto_install;
                    inner.last_check_at = last;
                }
                Ok(Some(Err(error))) => tracing::warn!(%error, "cannot read update settings"),
                _ => {}
            }
            match token_saved {
                Ok(Ok(token)) => inner.token_saved = token.is_some(),
                _ => tracing::warn!("cannot read the update token from Credential Manager"),
            }
        });
    }

    async fn token(&self) -> Result<Token, UpdateError> {
        let tokens = Arc::clone(&self.tokens);
        blocking(move || tokens.load()).await??.ok_or_else(|| {
            UpdateError::new(
                UpdateErrorCode::TokenMissing,
                "Добавьте токен GitHub в разделе «Обновления», чтобы проверять релизы",
            )
        })
    }

    async fn save_setting(&self, key: &'static str, value: String) -> Result<(), IpcError> {
        let app = Arc::clone(&self.app);
        blocking(move || {
            let storage = app.storage().ok_or_else(|| {
                IpcError::new(
                    ErrorCode::StorageUnavailable,
                    "Хранилище настроек недоступно",
                )
            })?;
            storage
                .with_conn(|conn| settings::set_value(conn, key, &value))
                .map_err(|e| IpcError::new(ErrorCode::StorageFailure, e.to_string()))
        })
        .await
        .map_err(|e| IpcError::new(ErrorCode::Internal, e.message))?
    }

    pub async fn set_auto_check(&self, enabled: bool) -> Result<UpdateStatus, IpcError> {
        self.save_setting(UPDATER_AUTO_CHECK_KEY, enabled.to_string())
            .await?;
        Ok(self.change(|inner| inner.auto_check = enabled))
    }

    pub async fn set_auto_install(&self, enabled: bool) -> Result<UpdateStatus, IpcError> {
        self.save_setting(UPDATER_AUTO_INSTALL_KEY, enabled.to_string())
            .await?;
        Ok(self.change(|inner| inner.auto_install = enabled))
    }

    /// The raw value comes from the WebView once and is never echoed back.
    pub async fn set_token(&self, raw: String) -> Result<UpdateStatus, IpcError> {
        let token =
            Token::parse(&raw).map_err(|e| IpcError::new(ErrorCode::InvalidArgument, e.message))?;
        drop(zeroize::Zeroizing::new(raw));
        let tokens = Arc::clone(&self.tokens);
        blocking(move || tokens.save(&token))
            .await
            .and_then(|saved| saved)
            .map_err(|e| IpcError::new(ErrorCode::Internal, e.message))?;
        Ok(self.change(|inner| {
            inner.token_saved = true;
            inner.token_expires_at = None;
            if matches!(inner.state(), UpdateState::Failed { .. }) {
                inner.state = Some(UpdateState::Idle);
            }
        }))
    }

    pub async fn clear_token(&self) -> Result<UpdateStatus, IpcError> {
        let tokens = Arc::clone(&self.tokens);
        blocking(move || tokens.clear())
            .await
            .and_then(|cleared| cleared)
            .map_err(|e| IpcError::new(ErrorCode::Internal, e.message))?;
        Ok(self.change(|inner| {
            inner.token_saved = false;
            inner.token_expires_at = None;
        }))
    }

    /// Checks `releases/latest`. `manual` checks are limited to one per 30 s.
    pub async fn check(&self, manual: bool) -> UpdateStatus {
        {
            let mut inner = self.lock();
            if inner.busy() || inner.bytes.is_some() {
                return self.status_of(&inner);
            }
            if manual {
                if inner
                    .last_manual_check
                    .is_some_and(|at| at.elapsed() < MANUAL_CHECK_INTERVAL)
                {
                    return self.status_of(&inner);
                }
                inner.last_manual_check = Some(Instant::now());
            }
            inner.state = Some(UpdateState::Checking);
        }
        self.change(|_| {});
        let (result, expiry) = self.find_update().await;
        let now = unix_now();
        if let Err(error) = self
            .save_setting(UPDATER_LAST_CHECK_KEY, now.to_string())
            .await
        {
            tracing::warn!(error = %error.message, "cannot store the update check time");
        }
        self.change(|inner| {
            inner.last_check_at = Some(now);
            if expiry.is_some() {
                inner.token_expires_at = expiry;
            }
            match result {
                Ok(Some(offer)) => {
                    inner.offer = Some(offer);
                    inner.state = Some(UpdateState::Available);
                }
                Ok(None) => {
                    inner.offer = None;
                    inner.state = Some(UpdateState::UpToDate { checked_at: now });
                }
                Err(error) => inner.state = Some(failed(error)),
            }
        })
    }

    async fn find_update(&self) -> (Result<Option<Offer>, UpdateError>, Option<String>) {
        let token = match self.token().await {
            Ok(token) => token,
            Err(error) => return (Err(error), None),
        };
        let path = format!("/repos/{REPOSITORY}/releases/latest");
        let response = match self.http.api_json(&path, &token, RELEASE_MAX_BYTES).await {
            Ok(response) => response,
            Err(error) => return (Err(error), None),
        };
        let expiry = response.token_expiry.clone();
        let result = async {
            let release = github::parse_release(&response.body, &self.http.policy().api_base())?;
            if release.version <= self.config.current_version {
                return Ok(None);
            }
            let (_keep, never) = watch::channel(false);
            let body = self
                .http
                .asset(
                    &release.manifest.api_url,
                    &token,
                    MANIFEST_MAX_BYTES,
                    never,
                    &mut |_, _| {},
                )
                .await?;
            let manifest = github::check_manifest(&body, &release)?;
            let signature = manifest
                .pointer(&format!("/platforms/{TARGET}/signature"))
                .and_then(|s| s.as_str())
                .unwrap_or_default()
                .to_owned();
            Ok(Some(Offer {
                info: UpdateInfo {
                    version: release.version.to_string(),
                    notes: release.notes.clone(),
                    published_at: release.published_at.clone(),
                },
                version: release.version,
                installer: release.installer,
                manifest,
                signature,
            }))
        }
        .await;
        (result, expiry)
    }

    /// Starts the download in the background; progress arrives as events.
    pub fn download(self: &Arc<Self>) -> UpdateStatus {
        let (offer, cancel) = {
            let mut inner = self.lock();
            let Some(offer) = inner.offer.clone() else {
                return self.status_of(&inner);
            };
            if inner.busy() || inner.bytes.is_some() {
                return self.status_of(&inner);
            }
            let (sender, receiver) = watch::channel(false);
            inner.cancel = Some(sender);
            inner.state = Some(UpdateState::Downloading {
                received: 0,
                total: Some(offer.installer.size),
            });
            (offer, receiver)
        };
        let status = self.change(|_| {});
        let this = Arc::clone(self);
        tauri::async_runtime::spawn(async move { this.run_download(offer, cancel).await });
        status
    }

    async fn run_download(self: Arc<Self>, offer: Offer, cancel: watch::Receiver<bool>) {
        let result = self.fetch_verified(&offer, cancel).await;
        self.change(|inner| {
            inner.cancel = None;
            match result {
                Ok(bytes) => {
                    inner.bytes = Some(Arc::new(bytes));
                    inner.state = Some(UpdateState::Ready);
                }
                Err(error) if error.code == UpdateErrorCode::Cancelled => {
                    inner.state = Some(UpdateState::Available);
                }
                Err(error) => inner.state = Some(failed(error)),
            }
        });
        self.auto_install_if_allowed().await;
    }

    async fn fetch_verified(
        &self,
        offer: &Offer,
        cancel: watch::Receiver<bool>,
    ) -> Result<Vec<u8>, UpdateError> {
        let token = self.token().await?;
        let mut last = Instant::now();
        let mut progress = |received: u64, total: Option<u64>| {
            if last.elapsed() >= PROGRESS_INTERVAL {
                last = Instant::now();
                self.set_state(UpdateState::Downloading { received, total });
            }
        };
        let bytes = self
            .http
            .asset(
                &offer.installer.api_url,
                &token,
                INSTALLER_MAX_BYTES,
                cancel,
                &mut progress,
            )
            .await?;
        self.verify(offer, bytes).await
    }

    async fn verify(&self, offer: &Offer, bytes: Vec<u8>) -> Result<Vec<u8>, UpdateError> {
        let pubkey = self.config.pubkey.clone();
        let (sig, version) = (offer.signature.clone(), offer.version.clone());
        blocking(move || {
            signature::verify(&pubkey, &sig, &bytes, &version)
                .map(|()| bytes)
                .map_err(UpdateError::from)
        })
        .await?
    }

    pub fn cancel_download(&self) -> UpdateStatus {
        let inner = self.lock();
        if let Some(cancel) = &inner.cancel {
            let _ = cancel.send(true);
        }
        self.status_of(&inner)
    }

    /// Installation the user asked for: may stop the owned model.
    pub async fn install(&self) -> UpdateStatus {
        self.run_install(Trigger::User).await
    }

    /// Back to `Ready` without a visible failure: an automatic attempt found
    /// the app not idle, or another installation holds maintenance.
    fn back_to_ready(&self) -> UpdateStatus {
        self.set_state(UpdateState::Ready)
    }

    /// Installation order of ADR 0002, section 5: checks and reversible
    /// steps first, the runtime shutdown and database close only after all of
    /// them succeeded.
    async fn run_install(&self, trigger: Trigger) -> UpdateStatus {
        let (offer, bytes) = {
            let mut inner = self.lock();
            let (Some(offer), Some(bytes)) = (inner.offer.clone(), inner.bytes.clone()) else {
                return self.status_of(&inner);
            };
            if inner.busy() {
                return self.status_of(&inner);
            }
            inner.state = Some(UpdateState::Installing);
            (offer, bytes)
        };
        self.change(|_| {});

        // 1. Checks that change nothing.
        if let Err(error) = self.verify(&offer, bytes.as_ref().clone()).await {
            return self.change(|inner| {
                inner.bytes = None;
                inner.state = Some(failed(error));
            });
        }
        if let Err(error) = blocking(temp_dir_writable).await.and_then(|r| r) {
            return self.set_state(failed(error));
        }
        // 2. No new tasks from here on.
        let maintenance = match self.gate.enter_maintenance() {
            Ok(maintenance) => maintenance,
            Err(Refusal::AlreadyInMaintenance) => return self.back_to_ready(),
            Err(Refusal::ActiveTasks(_)) if trigger == Trigger::Auto => {
                return self.back_to_ready();
            }
            Err(Refusal::ActiveTasks(_)) => {
                return self.set_state(UpdateState::Postponed {
                    reason: PostponeReason::ActiveTasks,
                });
            }
        };
        // 3. Reversible: stop the owned model, forget an external server.
        // The runtime is read again only now, under maintenance: nothing can
        // start any more, so an automatic installation that sees an owned
        // model in any state gives up instead of stopping it.
        if !self.stop_runtime(trigger).await {
            drop(maintenance);
            if trigger == Trigger::Auto {
                return self.back_to_ready();
            }
            return self.set_state(UpdateState::Postponed {
                reason: PostponeReason::RuntimeStopUnconfirmed,
            });
        }
        // 4. Irreversible from here: only a restart brings the app back.
        maintenance.keep_until_exit();
        self.change(|inner| inner.restart_required = true);
        if let Some(runtime) = &self.runtime
            && !runtime.shutdown(self.config.stop_timeout).await
        {
            return self.install_failed("Сервер модели не подтвердил завершение");
        }
        let app = Arc::clone(&self.app);
        let closed =
            blocking(move || app.storage().map_or(Ok(()), |storage| storage.close())).await;
        match closed {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                return self.install_failed(&format!("Не удалось закрыть базу данных: {error}"));
            }
            Err(error) => return self.install_failed(&error.message),
        }
        // 5. The installer replaces program files; on success the app exits.
        let installer = Arc::clone(&self.installer);
        let manifest = offer.manifest.clone();
        let outcome = blocking(move || installer.install(manifest, &bytes))
            .await
            .and_then(|r| r);
        match outcome {
            Ok(()) => self.install_failed("Установщик не запустился"),
            Err(error) => self.install_failed(&error.message),
        }
    }

    fn install_failed(&self, message: &str) -> UpdateStatus {
        tracing::error!(%message, "update installation failed");
        self.change(|inner| {
            inner.restart_required = true;
            inner.state = Some(UpdateState::Failed {
                code: UpdateErrorCode::InstallFailed,
                message: format!("{message}. Данные не изменены; перезапустите приложение"),
            });
        })
    }

    /// Requires a confirmed `Stopped`; `Failed` is stopped explicitly too.
    /// An automatic installation accepts only `Stopped` or an external
    /// server and never asks the owned runtime to stop.
    async fn stop_runtime(&self, trigger: Trigger) -> bool {
        let Some(runtime) = &self.runtime else {
            return true;
        };
        let deadline = Instant::now() + self.config.stop_timeout;
        loop {
            match runtime.state().await {
                None => return false,
                Some(RuntimeState::Stopped) => return true,
                Some(RuntimeState::External { .. }) => runtime.disconnect().await,
                Some(_) if trigger == Trigger::Auto => return false,
                Some(RuntimeState::Stopping { .. }) => {}
                Some(_) => runtime.stop().await,
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    /// Auto-install never stops a running owned model and never waits for
    /// tasks: it runs only when everything is already idle.
    async fn auto_install_if_allowed(&self) {
        let ready = {
            let inner = self.lock();
            inner.auto_install && inner.bytes.is_some() && !inner.busy()
        };
        if !ready || self.gate.active_tasks() > 0 {
            return;
        }
        let idle = match &self.runtime {
            None => true,
            Some(runtime) => matches!(
                runtime.state().await,
                Some(RuntimeState::Stopped | RuntimeState::External { .. })
            ),
        };
        if idle {
            self.run_install(Trigger::Auto).await;
        }
    }

    /// One schedule step: an automatic check when due and a token is saved;
    /// with auto-install on, also download and install when allowed.
    pub async fn scheduled(self: &Arc<Self>) {
        let (auto_check, auto_install, token_saved, last) = {
            let inner = self.lock();
            (
                inner.auto_check,
                inner.auto_install,
                inner.token_saved,
                inner.last_check_at,
            )
        };
        if auto_check && token_saved && check_due(last, unix_now()) {
            self.check(false).await;
        }
        if auto_install {
            let available = matches!(self.lock().state(), UpdateState::Available);
            if available {
                self.download();
            } else {
                self.auto_install_if_allowed().await;
            }
        }
    }

    pub fn spawn_schedule(self: &Arc<Self>) {
        let this = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(FIRST_CHECK_DELAY).await;
            loop {
                this.scheduled().await;
                tokio::time::sleep(SCHEDULE_TICK).await;
            }
        });
    }
}

/// The plugin writes the installer to %TEMP% (ADR 0002, section 6).
fn temp_dir_writable() -> Result<(), UpdateError> {
    tempfile::tempfile()
        .map(drop)
        .map_err(|_| internal("Временная папка Windows недоступна для записи"))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;
    use crate::runtime::supervisor::{FailureCode, SecurityChecks};
    use crate::state::StorageState;
    use crate::storage::Storage;
    use crate::storage::paths::StoragePaths;
    use crate::updater::http::tests::{reply, serve_holding_last};
    use crate::updater::signature::tests::{PAYLOAD, SIGNATURE, TEST_PUBKEY};
    use crate::updater::token::tests::{MemoryStore, test_token};

    /// Runtime whose `stop` either works or is ignored (a server that never
    /// confirms). `state` is a script: each read takes the first entry until
    /// one is left, to play a model starting between two reads.
    struct FakeRuntime {
        state: Mutex<Vec<RuntimeState>>,
        stop_works: bool,
        stops: AtomicUsize,
        shutdowns: AtomicUsize,
    }

    impl FakeRuntime {
        fn new(state: RuntimeState, stop_works: bool) -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(vec![state]),
                stop_works,
                stops: AtomicUsize::new(0),
                shutdowns: AtomicUsize::new(0),
            })
        }
        fn set(&self, state: RuntimeState) {
            *self.state.lock().expect("state") = vec![state];
        }
        fn script(&self, states: Vec<RuntimeState>) {
            *self.state.lock().expect("state") = states;
        }
    }

    impl RuntimeControl for Arc<FakeRuntime> {
        async fn state(&self) -> Option<RuntimeState> {
            let mut script = self.state.lock().expect("state");
            if script.len() > 1 {
                Some(script.remove(0))
            } else {
                script.first().cloned()
            }
        }
        async fn stop(&self) {
            self.stops.fetch_add(1, Ordering::SeqCst);
            if self.stop_works {
                self.set(RuntimeState::Stopped);
            }
        }
        async fn disconnect(&self) {
            self.set(RuntimeState::Stopped);
        }
        async fn shutdown(&self, _timeout: Duration) -> bool {
            self.shutdowns.fetch_add(1, Ordering::SeqCst);
            true
        }
    }

    /// Stands in for the NSIS launch, which would end the process.
    #[derive(Default)]
    struct FakeInstaller {
        installed: Mutex<Vec<Vec<u8>>>,
    }

    impl Installer for Arc<FakeInstaller> {
        fn install(&self, _manifest: serde_json::Value, bytes: &[u8]) -> Result<(), UpdateError> {
            self.installed.lock().expect("log").push(bytes.to_vec());
            Err(UpdateError::new(
                UpdateErrorCode::InstallFailed,
                "Установщик не запустился (тест)",
            ))
        }
    }

    type Service = UpdateService<Arc<FakeRuntime>, Arc<FakeInstaller>>;

    struct Harness {
        service: Arc<Service>,
        runtime: Arc<FakeRuntime>,
        installer: Arc<FakeInstaller>,
        gate: Arc<MaintenanceGate>,
        app: Arc<AppState>,
        seen: Arc<Mutex<Vec<String>>>,
        _dir: tempfile::TempDir,
    }

    fn release(port: u16, tag: &str) -> Vec<u8> {
        let base = format!("http://127.0.0.1:{port}/repos/{REPOSITORY}/releases/assets");
        let version = tag.trim_start_matches('v');
        let asset = |id: u64, name: String, size: usize| json!({ "id": id, "name": name, "state": "uploaded", "size": size, "url": format!("{base}/{id}") });
        serde_json::to_vec(&json!({
            "tag_name": tag, "draft": false, "prerelease": false,
            "published_at": "2026-12-20T10:00:00Z", "body": "Исправления",
            "assets": [
                asset(10, format!("Local.AI_{version}_x64-setup.exe"), PAYLOAD.len()),
                asset(12, "latest.json".to_owned(), 900),
            ],
        }))
        .expect("json")
    }

    fn manifest(port: u16) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "version": "0.2.2",
            "platforms": { TARGET: {
                "signature": SIGNATURE,
                "url": format!("http://127.0.0.1:{port}/repos/{REPOSITORY}/releases/assets/10"),
            } },
        }))
        .expect("json")
    }

    fn redirect(port: u16, path: &str) -> Vec<u8> {
        reply(
            "302 Found",
            &format!("Location: http://localhost:{port}{path}\r\n"),
            b"",
        )
    }

    /// Responses for a check that finds v0.2.2 and then the installer download.
    fn update_flow(port: u16, installer: &[u8]) -> Vec<Vec<u8>> {
        vec![
            reply(
                "200 OK",
                "github-authentication-token-expiration: 2027-03-01 00:00:00 UTC\r\n",
                &release(port, "v0.2.2"),
            ),
            redirect(port, "/signed/manifest?sig=secret"),
            reply("200 OK", "", &manifest(port)),
            redirect(port, "/signed/installer?sig=secret"),
            reply("200 OK", "", installer),
        ]
    }

    fn harness(
        responses: impl FnOnce(u16) -> Vec<Vec<u8>>,
        runtime: RuntimeState,
        stop_works: bool,
    ) -> Harness {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        // The last connection stays open briefly, as a stalled download would.
        let seen = serve_holding_last(listener, responses(port), Duration::from_secs(3));
        let dir = tempfile::tempdir().expect("dir");
        let app = Arc::new(AppState {
            paths: Some(StoragePaths::at_root(dir.path())),
            storage: StorageState::Ready(Storage::open_in(dir.path()).expect("db")),
        });
        let tokens = Arc::new(MemoryStore::default());
        tokens.save(&test_token()).expect("token");
        let gate = MaintenanceGate::new();
        let runtime = FakeRuntime::new(runtime, stop_works);
        let installer = Arc::new(FakeInstaller::default());
        let service = UpdateService::new(
            ServiceConfig {
                current_version: Version::new(0, 2, 1),
                pubkey: TEST_PUBKEY.to_owned(),
                policy: Policy::local(port),
                stop_timeout: Duration::from_millis(600),
            },
            tokens,
            Arc::clone(&gate),
            Some(Arc::clone(&runtime)),
            Arc::clone(&installer),
            Arc::clone(&app),
            Arc::new(|_| {}),
        )
        .expect("service");
        Harness {
            service,
            runtime,
            installer,
            gate,
            app,
            seen,
            _dir: dir,
        }
    }

    async fn settled(service: &Service) -> UpdateStatus {
        for _ in 0..200 {
            let status = service.status();
            if !matches!(
                status.state,
                UpdateState::Checking | UpdateState::Downloading { .. }
            ) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("update operation did not finish");
    }

    async fn downloaded(h: &Harness) -> UpdateStatus {
        h.service.load().await;
        let status = h.service.check(true).await;
        assert_eq!(status.state, UpdateState::Available, "{status:?}");
        h.service.download();
        settled(&h.service).await
    }

    fn ready_runtime() -> RuntimeState {
        RuntimeState::Ready {
            profile_id: "bonsai-8k".into(),
            port: 8080,
            pid: 4242,
            checks: SecurityChecks {
                auth_enforced: true,
                cors_restricted: true,
                model_path_matches: Some(true),
                ctx_size: Some(8192),
            },
        }
    }

    #[tokio::test]
    async fn finds_downloads_verifies_and_installs_in_the_safe_order() {
        let h = harness(|port| update_flow(port, PAYLOAD), ready_runtime(), true);
        let status = downloaded(&h).await;
        assert_eq!(status.state, UpdateState::Ready, "{status:?}");
        assert!(status.downloaded);
        assert_eq!(
            status.update.as_ref().map(|u| u.version.as_str()),
            Some("0.2.2")
        );
        assert_eq!(
            status.token_expires_at.as_deref(),
            Some("2027-03-01 00:00:00 UTC")
        );
        {
            let seen = h.seen.lock().expect("log");
            assert_eq!(seen.len(), 5);
            for signed in [&seen[2], &seen[4]] {
                assert!(!signed.to_lowercase().contains("authorization"), "{signed}");
            }
        }

        let status = h.service.install().await;
        // The model was stopped and confirmed before the irreversible steps.
        assert_eq!(h.runtime.stops.load(Ordering::SeqCst), 1);
        assert_eq!(h.runtime.shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(
            h.installer.installed.lock().expect("log").as_slice(),
            [PAYLOAD.to_vec()]
        );
        // The fake installer fails: the app asks for a restart and stays closed.
        assert!(matches!(
            status.state,
            UpdateState::Failed {
                code: UpdateErrorCode::InstallFailed,
                ..
            }
        ));
        assert!(status.restart_required);
        assert!(
            h.gate.begin_task().is_err(),
            "no starts after the database is closed"
        );
        let storage = h.app.storage().expect("storage");
        assert!(matches!(
            storage.with_conn(|_| Ok(())),
            Err(crate::storage::StorageError::Closed)
        ));
        // A second install does not run again.
        h.service.install().await;
        assert_eq!(h.installer.installed.lock().expect("log").len(), 1);
    }

    #[tokio::test]
    async fn same_or_older_version_is_up_to_date() {
        let h = harness(
            |port| vec![reply("200 OK", "", &release(port, "v0.2.1"))],
            RuntimeState::Stopped,
            true,
        );
        h.service.load().await;
        let status = h.service.check(true).await;
        assert!(
            matches!(status.state, UpdateState::UpToDate { .. }),
            "{status:?}"
        );
        assert!(status.update.is_none());
        assert!(status.last_check_at.is_some());
    }

    #[tokio::test]
    async fn changed_installer_is_rejected_and_not_kept() {
        let mut tampered = PAYLOAD.to_vec();
        tampered[0] ^= 1;
        let h = harness(
            move |port| update_flow(port, &tampered),
            RuntimeState::Stopped,
            true,
        );
        let status = downloaded(&h).await;
        assert!(matches!(
            status.state,
            UpdateState::Failed {
                code: UpdateErrorCode::SignatureInvalid,
                ..
            }
        ));
        assert!(!status.downloaded);
        h.service.install().await;
        assert!(h.installer.installed.lock().expect("log").is_empty());
    }

    #[tokio::test]
    async fn missing_token_makes_no_request() {
        let h = harness(
            |port| vec![reply("200 OK", "", &release(port, "v0.2.2"))],
            RuntimeState::Stopped,
            true,
        );
        h.service.clear_token().await.expect("clear");
        let status = h.service.check(true).await;
        assert!(matches!(
            status.state,
            UpdateState::Failed {
                code: UpdateErrorCode::TokenMissing,
                ..
            }
        ));
        assert!(h.seen.lock().expect("log").is_empty());
    }

    #[tokio::test]
    async fn parallel_and_repeated_manual_checks_make_one_request() {
        let h = harness(
            |port| vec![reply("200 OK", "", &release(port, "v0.2.1"))],
            RuntimeState::Stopped,
            true,
        );
        h.service.load().await;
        let (a, b) = tokio::join!(h.service.check(true), h.service.check(true));
        assert!(
            matches!(a.state, UpdateState::UpToDate { .. })
                || matches!(b.state, UpdateState::UpToDate { .. })
        );
        h.service.check(true).await;
        assert_eq!(h.seen.lock().expect("log").len(), 1);
    }

    #[tokio::test]
    async fn install_is_postponed_while_a_task_runs() {
        let h = harness(
            |port| update_flow(port, PAYLOAD),
            RuntimeState::Stopped,
            true,
        );
        downloaded(&h).await;
        let pass = h.gate.begin_task().expect("pass");
        let status = h.service.install().await;
        assert_eq!(
            status.state,
            UpdateState::Postponed {
                reason: PostponeReason::ActiveTasks
            }
        );
        assert!(status.downloaded && !status.restart_required);
        drop(pass);
        assert!(h.installer.installed.lock().expect("log").is_empty());
    }

    #[tokio::test]
    async fn unconfirmed_stop_postpones_and_keeps_the_app_working() {
        let failed = RuntimeState::Failed {
            code: FailureCode::TerminationUnconfirmed,
            message: "still running".into(),
            process_alive: true,
        };
        let h = harness(|port| update_flow(port, PAYLOAD), failed, false);
        downloaded(&h).await;
        let status = h.service.install().await;
        assert_eq!(
            status.state,
            UpdateState::Postponed {
                reason: PostponeReason::RuntimeStopUnconfirmed
            }
        );
        // `Failed` is not treated as stopped: stop was requested.
        assert!(h.runtime.stops.load(Ordering::SeqCst) >= 1);
        assert_eq!(h.runtime.shutdowns.load(Ordering::SeqCst), 0);
        let _pass = h.gate.begin_task().expect("gate open again");
        let storage = h.app.storage().expect("storage");
        storage.with_conn(|_| Ok(())).expect("database still open");
    }

    #[tokio::test]
    async fn external_server_is_disconnected_not_stopped() {
        let external = RuntimeState::External {
            port: 8080,
            healthy: Some(true),
        };
        let h = harness(|port| update_flow(port, PAYLOAD), external, true);
        downloaded(&h).await;
        h.service.install().await;
        assert_eq!(h.runtime.stops.load(Ordering::SeqCst), 0);
        assert_eq!(h.installer.installed.lock().expect("log").len(), 1);
    }

    #[tokio::test]
    async fn auto_install_waits_for_a_stopped_model() {
        let h = harness(|port| update_flow(port, PAYLOAD), ready_runtime(), true);
        h.service.set_auto_install(true).await.expect("auto");
        let status = downloaded(&h).await;
        assert_eq!(status.state, UpdateState::Ready);
        assert_eq!(
            h.runtime.stops.load(Ordering::SeqCst),
            0,
            "auto-install never stops a model"
        );
        h.runtime.set(RuntimeState::Stopped);
        h.service.scheduled().await;
        assert_eq!(h.installer.installed.lock().expect("log").len(), 1);
    }

    #[tokio::test]
    async fn parallel_installs_run_the_installer_once() {
        let h = harness(
            |port| update_flow(port, PAYLOAD),
            RuntimeState::Stopped,
            true,
        );
        downloaded(&h).await;
        let (a, b) = tokio::join!(h.service.install(), h.service.install());
        assert!(a.restart_required || b.restart_required);
        assert_eq!(h.installer.installed.lock().expect("log").len(), 1);
        assert_eq!(h.runtime.shutdowns.load(Ordering::SeqCst), 1);
    }

    /// Regression: the model starts after the idle check but before
    /// maintenance. The automatic installation must leave it running.
    #[tokio::test]
    async fn auto_install_never_stops_a_model_that_started_meanwhile() {
        let h = harness(
            |port| update_flow(port, PAYLOAD),
            RuntimeState::Stopped,
            true,
        );
        h.service.set_auto_install(true).await.expect("auto");
        h.service.load().await;
        h.service.check(true).await;
        // Hold a task during the download so the automatic attempt waits.
        let pass = h.gate.begin_task().expect("pass");
        h.service.download();
        let status = settled(&h.service).await;
        assert_eq!(status.state, UpdateState::Ready);
        drop(pass);

        let starting = RuntimeState::Starting {
            phase: crate::runtime::supervisor::StartPhase::Loading,
            profile_id: "bonsai-8k".into(),
            port: 8080,
            pid: Some(4242),
        };
        // First read (idle check): stopped. Every later read: starting.
        h.runtime.script(vec![RuntimeState::Stopped, starting]);
        h.service.scheduled().await;

        assert_eq!(
            h.runtime.stops.load(Ordering::SeqCst),
            0,
            "model was asked to stop"
        );
        assert_eq!(h.runtime.shutdowns.load(Ordering::SeqCst), 0);
        assert!(h.installer.installed.lock().expect("log").is_empty());
        let status = h.service.status();
        assert_eq!(status.state, UpdateState::Ready);
        assert!(status.downloaded && !status.restart_required);
        let _pass = h.gate.begin_task().expect("gate open again");
        h.app
            .storage()
            .expect("storage")
            .with_conn(|_| Ok(()))
            .expect("database open");
    }

    #[tokio::test]
    async fn cancelled_download_returns_to_available() {
        let h = harness(
            |port| {
                let mut flow = update_flow(port, PAYLOAD);
                // Headers promise more than is sent, then the server goes quiet.
                flow[4] = b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\n\r\npartial".to_vec();
                flow
            },
            RuntimeState::Stopped,
            true,
        );
        h.service.load().await;
        h.service.check(true).await;
        h.service.download();
        tokio::time::sleep(Duration::from_millis(200)).await;
        h.service.cancel_download();
        let status = settled(&h.service).await;
        assert_eq!(status.state, UpdateState::Available, "{status:?}");
        assert!(!status.downloaded);
    }

    #[test]
    fn automatic_checks_are_due_once_a_day() {
        assert!(check_due(None, 1_000));
        assert!(!check_due(Some(1_000), 1_000 + CHECK_INTERVAL_SECS - 1));
        assert!(check_due(Some(1_000), 1_000 + CHECK_INTERVAL_SECS));
        assert!(
            check_due(Some(5_000), 1_000),
            "a clock moved back does not block checks"
        );
    }

    #[test]
    fn status_matches_the_contract() {
        let status = UpdateStatus {
            seq: 4,
            current_version: "0.2.1".into(),
            state: UpdateState::Downloading {
                received: 1024,
                total: Some(4096),
            },
            update: Some(UpdateInfo {
                version: "0.2.2".into(),
                notes: Some("Исправления".into()),
                published_at: Some("2026-12-20T10:00:00Z".into()),
            }),
            downloaded: false,
            auto_check: true,
            auto_install: false,
            token_saved: true,
            token_expires_at: Some("2027-03-01 00:00:00 UTC".into()),
            last_check_at: Some(1_797_400_000),
            restart_required: false,
        };
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../src/shared/ipc/contract.fixture.json"
        ))
        .expect("fixture");
        assert_eq!(
            serde_json::to_value(status).expect("json"),
            fixture["updateStatus"]
        );
        let failed = UpdateState::Failed {
            code: UpdateErrorCode::TokenMissing,
            message: "m".into(),
        };
        assert_eq!(
            serde_json::to_value(failed).expect("json"),
            fixture["updateFailed"]
        );
    }
}
