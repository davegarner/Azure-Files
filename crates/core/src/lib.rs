//! Core library for the desktop storage client.
//!
//! Dependencies point one way:
//!
//! ```text
//! accounts            use cases for accounts; the only code naming backends
//! ops  transfers      use cases for files and folders
//! rename              many files and folders at once
//! compare             what one folder has that another lacks
//! sync                what to transfer to bring a folder up to date with a local one, or back
//! usage               what takes up the space in a folder
//! listing  search     recursive listings, shared by the use cases; finding files
//! backends            Azure Blob, Amazon S3, Microsoft Graph, the disks of this computer
//! speed               the user's speed limits; depends on nothing here
//! storage             the interface and its types; depends on nothing here
//! ```
//!
//! `listing`, `ops` and `transfers` see only [`storage::Storage`], so they work
//! for any backend. `auth` and `secrets` serve `accounts` and `backends`.
//!
//! No UI / Tauri dependency: everything here is reusable from a CLI or
//! background service.

pub mod accounts;
pub mod auth;
pub mod backends;
pub mod compare;
pub mod listing;
pub mod ops;
pub mod rename;
pub mod search;
pub mod secrets;
pub mod speed;
pub mod storage;
pub mod sync;
mod time;
pub mod transfers;
pub mod usage;

pub use auth::conn_string::{ConnStringError, ConnectionString};
pub use auth::entra::{
    admin_approval_url, EntraConfig, EntraCredential, EntraError, Prompt, RefreshListener, ONEDRIVE_SCOPE, OWN_FILES_SCOPE,
    SHAREPOINT_SCOPE, SHARED_CLIENT_ID,
};
pub use auth::shared_key::SharedKeyPolicy;
pub use backends::azure::client::{client_from_conn_string, client_from_entra, AccountClient};
pub use listing::{folder_stats, FolderStats};
pub use storage::{BlobEntry, ErrorKind, ListPage, Storage, StorageError};
