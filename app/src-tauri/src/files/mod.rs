//! Blobs as files on this computer: the cache of opened copies, showing them,
//! watching them for saves, uploading them back, dragging them out.

pub mod cache;
pub mod drag_out;
pub mod save_back;
pub mod settings;
pub mod viewer;
pub mod watch;

/// Which blob a local file is a copy of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRef {
    pub account_id: String,
    pub container: String,
    pub blob_name: String,
}
