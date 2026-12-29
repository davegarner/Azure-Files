//! What the backends' uploads share: block reads and content types.

use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use crate::storage::TransferError;

/// Content type from file extension; `application/octet-stream` otherwise.
pub fn guess_content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

fn read_block(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>, TransferError> {
    let mut f = std::fs::File::open(path).map_err(TransferError::io(path))?;
    f.seek(SeekFrom::Start(offset)).map_err(TransferError::io(path))?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(TransferError::io(path))?;
    Ok(buf)
}

pub(crate) async fn read_block_async(path: PathBuf, offset: u64, len: usize) -> Result<Vec<u8>, TransferError> {
    tokio::task::spawn_blocking(move || read_block(&path, offset, len))
        .await
        .map_err(|e| TransferError::Io { path: PathBuf::new(), source: std::io::Error::other(e) })?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types() {
        assert_eq!(guess_content_type(Path::new("a/B.JPG")), "image/jpeg");
        assert_eq!(guess_content_type(Path::new("noext")), "application/octet-stream");
    }
}
