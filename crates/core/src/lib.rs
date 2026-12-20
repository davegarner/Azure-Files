//! Core library for the Azure Blob desktop client.
//!
//! No UI / Tauri dependency: everything here is reusable from a CLI or
//! background service.

pub mod accounts;
pub mod auth;
pub mod client;
pub mod dfs;
pub mod listing;
pub mod ops;
pub mod secrets;
pub mod transfers;

pub use auth::conn_string::{ConnStringError, ConnectionString};
pub use auth::entra::{EntraConfig, EntraCredential, EntraError, RefreshListener};
pub use auth::shared_key::SharedKeyPolicy;
pub use azure_core::{error::ErrorKind as AzureErrorKind, http::StatusCode, Error as AzureError};
pub use client::{client_from_conn_string, client_from_entra, list_container_names, AccountClient};
pub use listing::{folder_stats, list_folder, BlobEntry, FolderStats, ListPage};
