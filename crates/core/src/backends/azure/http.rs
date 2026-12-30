//! The HTTP client the Azure SDK sends through.
//!
//! The SDK's own gives a request 60 seconds until the answer, sending
//! included: too short for a block on a slow connection. Requests with a
//! larger body therefore go through a client without that limit, watched for
//! stalls instead, and keep to the user's speed limit.

use std::{
    pin::Pin,
    sync::Arc,
    task::{ready, Context, Poll},
    time::Duration,
};

use async_trait::async_trait;
use azure_core::{
    error::ErrorKind,
    http::{new_http_client, AsyncRawResponse, Body, HttpClient, Request, Transport},
    stream::SeekableStream,
    Error, Result,
};
use futures::AsyncRead;

use crate::backends::upload::{Flow, PacedBody, PIECE};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug)]
struct Http {
    usual: Arc<dyn HttpClient>,
    uploads: reqwest::Client,
}

pub(super) fn transport() -> Result<Transport> {
    let uploads = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| Error::with_error(ErrorKind::Other, e, "couldn't set up the connection"))?;
    Ok(Transport::new(Arc::new(Http { usual: new_http_client(None), uploads })))
}

#[async_trait]
impl HttpClient for Http {
    async fn execute_request(&self, request: &Request) -> Result<AsyncRawResponse> {
        let data = match request.body() {
            Body::Bytes(data) if data.len() > PIECE => data.clone(),
            _ => return self.usual.execute_request(request).await,
        };
        let flow = Flow::new();
        let mut request = request.clone();
        // Without a length the body would go out "chunked", which Azure refuses.
        request.insert_header("content-length", data.len().to_string());
        request.set_body(Body::SeekableStream(Box::new(PacedBody::new(data, flow.clone()))));
        let sent = flow.watch(self.uploads.execute_request(&request)).await;
        sent.unwrap_or_else(|| Err(Error::with_message(ErrorKind::Io, "the upload stalled")))
    }
}

#[async_trait]
impl SeekableStream for PacedBody {
    async fn reset(&mut self) -> Result<()> {
        self.rewind();
        Ok(())
    }

    fn len(&self) -> Option<u64> {
        Some(PacedBody::len(self) as u64)
    }

    fn buffer_size(&self) -> usize {
        PIECE
    }
}

impl AsyncRead for PacedBody {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut [u8]) -> Poll<std::io::Result<usize>> {
        let piece = ready!(self.poll_piece(cx, buf.len()));
        buf[..piece.len()].copy_from_slice(&piece);
        Poll::Ready(Ok(piece.len()))
    }
}
