//! Shared by the emulator tests: a connection that can be cut.

use std::sync::{
    atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering},
    Arc,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// Passes bytes on to a server, and cuts every connection each time another
/// `cut_every` bytes went through, `cuts` times in all.
pub struct FlakyProxy {
    pub port: u16,
    pub cuts_made: Arc<AtomicU32>,
    /// Bytes that went through, both ways.
    pub passed: Arc<AtomicU64>,
}

impl FlakyProxy {
    pub async fn start(to: &'static str, cut_every: i64, cuts: u32) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (cuts_made, passed) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU64::new(0)));
        let left = Arc::new(AtomicI64::new(cut_every));
        let (cut, _) = tokio::sync::broadcast::channel::<()>(16);
        let (made, total) = (cuts_made.clone(), passed.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect(to).await.unwrap();
                let (cr, cw) = client.into_split();
                let (sr, sw) = server.into_split();
                let pump = |mut from: tokio::net::tcp::OwnedReadHalf, mut into: tokio::net::tcp::OwnedWriteHalf| {
                    let (left, made, total, cut) = (left.clone(), made.clone(), total.clone(), cut.clone());
                    let mut stop = cut.subscribe();
                    async move {
                        let mut buf = vec![0u8; 64 * 1024];
                        loop {
                            let n = tokio::select! {
                                n = from.read(&mut buf) => n.unwrap_or(0),
                                _ = stop.recv() => 0,
                            };
                            if n == 0 {
                                return;
                            }
                            total.fetch_add(n as u64, Ordering::SeqCst);
                            if left.fetch_sub(n as i64, Ordering::SeqCst) <= n as i64 && made.load(Ordering::SeqCst) < cuts {
                                left.store(cut_every, Ordering::SeqCst);
                                made.fetch_add(1, Ordering::SeqCst);
                                let _ = cut.send(());
                                return;
                            }
                            if into.write_all(&buf[..n]).await.is_err() {
                                return;
                            }
                        }
                    }
                };
                let (up, down) = (pump(cr, sw), pump(sr, cw));
                tokio::spawn(async move {
                    tokio::select! { _ = up => {}, _ = down => {} }
                });
            }
        });
        Self { port, cuts_made, passed }
    }
}
