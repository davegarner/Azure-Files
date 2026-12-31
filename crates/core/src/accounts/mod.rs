//! Storage accounts: what one is ([`model`]), where they are kept ([`store`]),
//! how one becomes a connected client ([`connect`]), and what the user can do
//! with them ([`service`]).

pub mod connect;
pub mod model;
pub mod service;
pub mod store;

pub use connect::AccountError;
pub use model::{new_account_id, Account, AuthConfig, Provider, LOCAL_ACCOUNT_ID};
pub use service::{AccountService, NewS3Account};
pub use store::{AccountStore, AccountStoreError};
