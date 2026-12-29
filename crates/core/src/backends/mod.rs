//! Implementations of [`Storage`](crate::storage::Storage), one per kind of
//! service. Only `accounts::connect` names them; everything else works through
//! the interface.

pub mod azure;
pub mod graph;
pub mod s3;
mod upload;
