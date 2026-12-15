use std::path::PathBuf;

use crate::storage::Storage;
use crate::storage::paths::StoragePaths;

/// Application-wide state shared with command handlers.
#[derive(Debug)]
pub struct AppState {
    /// `None` only when the location itself could not be determined.
    pub paths: Option<StoragePaths>,
    pub storage: StorageState,
}

#[derive(Debug)]
pub enum StorageState {
    Ready(Storage),
    /// The database could not be opened; the file (if any) is left untouched
    /// and the reason is shown to the user instead of silently resetting data.
    Unavailable {
        database_path: Option<PathBuf>,
        reason: String,
    },
}

impl AppState {
    pub fn storage(&self) -> Option<&Storage> {
        match &self.storage {
            StorageState::Ready(storage) => Some(storage),
            StorageState::Unavailable { .. } => None,
        }
    }
}
