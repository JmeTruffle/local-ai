use serde::Serialize;

/// Stable machine-readable error codes shared with the frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidArgument,
    StorageUnavailable,
    StorageFailure,
    InstallNotSelected,
    InstallInvalid,
    AlreadyRunning,
    Busy,
    PreviousProcessRunning,
    ExternalConnected,
    NotExternal,
    ShuttingDown,
    SupervisorUnavailable,
    DialogFailed,
    FolderUnavailable,
    UpdateInProgress,
    UpdaterUnavailable,
    RuntimeNotReady,
    GenerationBusy,
    GenerationActive,
    ContextExceeded,
    RuntimeStopped,
    ConnectionLost,
    Timeout,
    ServerError,
    ResponseInvalid,
    ResponseTooLarge,
    ReasoningCheckFailed,
    ReasoningLimitUnsupported,
    NotFound,
    Internal,
}

/// Error payload returned over IPC. Carries no stack traces or internal details
/// beyond a human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IpcError {
    pub code: ErrorCode,
    pub message: String,
}

impl IpcError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl From<crate::runtime::supervisor::CommandError> for IpcError {
    fn from(error: crate::runtime::supervisor::CommandError) -> Self {
        use crate::runtime::supervisor::CommandError as E;
        let code = match error {
            E::AlreadyRunning => ErrorCode::AlreadyRunning,
            E::Busy => ErrorCode::Busy,
            E::PreviousProcessRunning => ErrorCode::PreviousProcessRunning,
            E::ExternalConnected => ErrorCode::ExternalConnected,
            E::NotExternal => ErrorCode::NotExternal,
            E::ShuttingDown => ErrorCode::ShuttingDown,
            E::Unavailable => ErrorCode::SupervisorUnavailable,
        };
        Self::new(code, error.to_string())
    }
}
