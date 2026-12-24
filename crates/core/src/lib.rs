//! Core library for the desktop storage client.
//!
//! [`storage::Storage`] is the interface a backend implements; [`azure`] is
//! the Azure Blob backend, [`s3`] the Amazon S3 one and [`graph`] the one for
//! OneDrive and SharePoint. `listing`, `ops` and `transfers` are written
//! against the interface and work for any backend.
//!
//! No UI / Tauri dependency: everything here is reusable from a CLI or
//! background service.

pub mod accounts;
pub mod auth;
pub mod azure;
pub mod graph;
pub mod listing;
pub mod ops;
pub mod s3;
pub mod secrets;
pub mod storage;
pub mod transfers;

pub use auth::conn_string::{ConnStringError, ConnectionString};
pub use auth::entra::{EntraConfig, EntraCredential, EntraError, RefreshListener, ONEDRIVE_SCOPE, SHAREPOINT_SCOPE};
pub use auth::shared_key::SharedKeyPolicy;
pub use azure::client::{client_from_conn_string, client_from_entra, AccountClient};
pub use listing::{folder_stats, BlobEntry, FolderStats, ListPage};
pub use storage::{ErrorKind, Storage, StorageError};
