//! The errors that cross the [`Storage`](super::Storage) interface.

use std::path::{Path, PathBuf};

/// What went wrong, as far as callers act on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Credentials missing, expired or refused: the user must sign in again.
    Auth,
    /// The item does not exist.
    NotFound,
    /// Something already exists where the item was to be created.
    AlreadyExists,
    /// The connection dropped or the service is busy: trying again may work.
    Interrupted,
    /// The file is no longer the one that was asked for.
    Changed,
    Other,
}

/// A storage failure. Displays as the provider's own message.
#[derive(Debug)]
pub struct StorageError {
    kind: ErrorKind,
    message: String,
    source: Option<Box<dyn std::error::Error + Send + Sync>>,
}

/// HTTP answers that ask for another try later.
pub(crate) fn is_busy(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

impl StorageError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), source: None }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Other, message)
    }

    /// Keep the provider's error as the cause.
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    /// The same error with a different kind.
    pub fn with_kind(mut self, kind: ErrorKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Credential failure: "sign in again" rather than "this item failed".
    pub fn is_auth(&self) -> bool {
        self.kind == ErrorKind::Auth
    }
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_deref().map(|e| e as &(dyn std::error::Error + 'static))
    }
}

/// Why a transfer stopped.
#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("cancelled")]
    Cancelled,
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{0}")]
    Storage(#[from] StorageError),
    #[error("unsafe blob name for a local path: {0}")]
    UnsafeName(String),
}

impl TransferError {
    pub(crate) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Self + '_ {
        move |source| TransferError::Io { path: path.to_path_buf(), source }
    }

    /// Worth trying again (see [`ErrorKind::Interrupted`]).
    pub fn is_interrupted(&self) -> bool {
        matches!(self, TransferError::Storage(e) if e.kind() == ErrorKind::Interrupted)
    }

    /// Storage auth failure (expired Entra session etc.).
    pub fn is_auth(&self) -> bool {
        matches!(self, TransferError::Storage(e) if e.is_auth())
    }
}
