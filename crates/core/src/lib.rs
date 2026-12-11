//! Core library for the Azure Blob desktop client.
//!
//! No UI / Tauri dependency: everything here is reusable from a CLI or
//! background service.

pub mod accounts;
pub mod auth;
pub mod client;
pub mod secrets;

pub use auth::conn_string::{ConnStringError, ConnectionString};
pub use auth::entra::{EntraConfig, EntraCredential, EntraError, RefreshListener};
pub use auth::shared_key::SharedKeyPolicy;
pub use azure_core::{error::ErrorKind as AzureErrorKind, Error as AzureError};
pub use azure_storage_blob::BlobServiceClient;
pub use client::{list_container_names, service_client_from_conn_string, service_client_from_entra};
