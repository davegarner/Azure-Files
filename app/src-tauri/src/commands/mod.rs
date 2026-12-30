//! The app's API to the UI: Tauri commands that unpack arguments, call the
//! core or a service of this app, and turn failures into
//! [`CommandError`](crate::error::CommandError). No logic of their own.

pub mod accounts;
pub mod between;
pub mod browse;
pub mod compare;
pub mod current;
pub mod files;
pub mod items;
pub mod settings;
pub mod sync;
pub mod transfers;
pub mod updates;
pub mod usage;
