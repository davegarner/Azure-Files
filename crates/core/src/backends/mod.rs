//! Implementations of [`Storage`](crate::storage::Storage), one per kind of
//! service, and one for the disks of this computer. Only `accounts::connect` names them; everything else works through
//! the interface.

pub mod azure;
pub mod graph;
pub mod local;
pub mod s3;
mod upload;
