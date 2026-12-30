//! What the backends' uploads share: block reads, content types, and request
//! bodies that keep to the speed limit and notice a dead connection.

use std::{
    future::Future,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{ready, Context, Poll},
    time::Duration,
};

use bytes::Bytes;
use futures::Stream;
use tokio::time::{Instant, Sleep};

use crate::{speed::UPLOADS, storage::TransferError};

/// Bodies are sent, and held back, in pieces of this size.
pub(crate) const PIECE: usize = 64 * 1024;
/// An upload that sends nothing for this long has lost its connection. Also
/// the time a service gets to answer once it has everything.
const STALLED: Duration = Duration::from_secs(120);

/// How many blocks of one file to send at a time. One when there is a speed
/// limit: more would not be faster, only take longer to finish each.
pub(crate) fn parallel(usual: usize) -> usize {
    if UPLOADS.is_set() { 1 } else { usual }
}

/// Waits until a piece may be sent.
#[derive(Debug, Default)]
pub(crate) struct Gate(Option<Pin<Box<Sleep>>>);

impl Gate {
    /// Ready once for each piece: send it then.
    pub fn poll_pass(&mut self, cx: &mut Context<'_>, piece: usize) -> Poll<()> {
        if self.0.is_none() {
            match UPLOADS.reserve(piece) {
                None => return Poll::Ready(()),
                Some(at) => self.0 = Some(Box::pin(tokio::time::sleep_until(at))),
            }
        }
        if let Some(wait) = &mut self.0 {
            ready!(wait.as_mut().poll(cx));
        }
        self.0 = None;
        Poll::Ready(())
    }
}

/// When a request body last got anything away.
#[derive(Debug, Clone)]
pub(crate) struct Flow(Arc<Mutex<Instant>>);

impl Flow {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn moved(&self) {
        *self.0.lock().expect("flow lock") = Instant::now();
    }

    /// Run the request `f` whose body reports here; `None` when it stalled. A
    /// time limit for the whole request would fail on a slow connection.
    pub async fn watch<T>(&self, f: impl Future<Output = T>) -> Option<T> {
        let stalled = async {
            loop {
                let until = *self.0.lock().expect("flow lock") + STALLED;
                if until <= Instant::now() {
                    return;
                }
                tokio::time::sleep_until(until).await;
            }
        };
        tokio::select! {
            r = f => Some(r),
            () = stalled => None,
        }
    }
}

/// A request body: `data` in pieces, no faster than the user allows.
#[derive(Debug)]
pub(crate) struct PacedBody {
    data: Bytes,
    at: usize,
    gate: Gate,
    flow: Flow,
}

impl PacedBody {
    pub fn new(data: Bytes, flow: Flow) -> Self {
        flow.moved();
        Self { data, at: 0, gate: Gate::default(), flow }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn rewind(&mut self) {
        self.at = 0;
    }

    /// The next piece of at most `max` bytes; empty at the end.
    pub fn poll_piece(&mut self, cx: &mut Context<'_>, max: usize) -> Poll<Bytes> {
        let n = (self.data.len() - self.at).min(max).min(PIECE);
        if n > 0 {
            ready!(self.gate.poll_pass(cx, n));
            self.flow.moved();
        }
        let piece = self.data.slice(self.at..self.at + n);
        self.at += n;
        Poll::Ready(piece)
    }
}

/// A copy starts where this one is.
impl Clone for PacedBody {
    fn clone(&self) -> Self {
        Self { data: self.data.clone(), at: self.at, gate: Gate::default(), flow: self.flow.clone() }
    }
}

impl Stream for PacedBody {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let piece = ready!(self.poll_piece(cx, PIECE));
        Poll::Ready((!piece.is_empty()).then_some(Ok(piece)))
    }
}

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

    #[tokio::test(start_paused = true)]
    async fn a_body_that_keeps_moving_may_take_long() {
        let flow = Flow::new();
        let slow = async {
            for _ in 0..10 {
                tokio::time::sleep(STALLED / 2).await;
                flow.moved();
            }
            7
        };
        assert_eq!(flow.watch(slow).await, Some(7));
        assert_eq!(flow.watch(std::future::pending::<()>()).await, None);
    }

    #[tokio::test]
    async fn a_body_arrives_whole() {
        use futures::TryStreamExt;
        let data: Vec<u8> = (0..PIECE * 2 + 5).map(|i| i as u8).collect();
        let pieces: Vec<Bytes> = PacedBody::new(data.clone().into(), Flow::new()).try_collect().await.unwrap();
        assert_eq!(pieces.iter().map(Bytes::len).collect::<Vec<_>>(), [PIECE, PIECE, 5]);
        assert_eq!(pieces.concat(), data);
    }

    #[test]
    fn content_types() {
        assert_eq!(guess_content_type(Path::new("a/B.JPG")), "image/jpeg");
        assert_eq!(guess_content_type(Path::new("noext")), "application/octet-stream");
    }
}
