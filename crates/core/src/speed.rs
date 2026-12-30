//! The speed limits the user sets, shared by everything this process
//! transfers.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};

use tokio::time::Instant;

/// Limits all uploads together.
pub static UPLOADS: SpeedLimit = SpeedLimit::new();
/// Limits all downloads together.
pub static DOWNLOADS: SpeedLimit = SpeedLimit::new();

/// Slower than this, services take a transfer for a dead connection.
pub const SLOWEST: u64 = 100 * 1024;

/// Hands out moments at which the next bytes may go, one after the other, so
/// that together they keep to the limit however many transfers ask.
pub struct SpeedLimit {
    /// Bytes per second; 0 = no limit.
    rate: AtomicU64,
    /// When everything allowed so far has gone.
    free_at: Mutex<Option<Instant>>,
}

impl SpeedLimit {
    pub const fn new() -> Self {
        Self { rate: AtomicU64::new(0), free_at: Mutex::new(None) }
    }

    /// Bytes per second, at least [`SLOWEST`]; `None` = no limit. Applies to
    /// what is already running too.
    pub fn set(&self, rate: Option<u64>) {
        self.rate.store(rate.map_or(0, |r| r.max(SLOWEST)), Ordering::Relaxed);
        *self.free_at.lock().expect("speed limit lock") = None;
    }

    /// Bytes per second; `None` = no limit.
    pub fn get(&self) -> Option<u64> {
        Some(self.rate.load(Ordering::Relaxed)).filter(|r| *r > 0)
    }

    pub fn is_set(&self) -> bool {
        self.get().is_some()
    }

    /// When the next `bytes` may go; `None` = now.
    pub fn reserve(&self, bytes: usize) -> Option<Instant> {
        let (start, _) = self.take(bytes)?;
        (start > Instant::now()).then_some(start)
    }

    /// When the time for `bytes` that are already here is over.
    pub fn spend(&self, bytes: usize) -> Option<Instant> {
        Some(self.take(bytes)?.1)
    }

    /// The time `bytes` take: from when to when.
    fn take(&self, bytes: usize) -> Option<(Instant, Instant)> {
        let rate = self.get()?;
        let now = Instant::now();
        let mut free_at = self.free_at.lock().expect("speed limit lock");
        let start = free_at.map_or(now, |t| t.max(now));
        let end = start + Duration::from_secs_f64(bytes as f64 / rate as f64);
        *free_at = Some(end);
        Some((start, end))
    }
}

impl Default for SpeedLimit {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn everyone_together_keeps_to_the_limit() {
        let limit = SpeedLimit::new();
        assert_eq!(limit.reserve(1 << 30), None);

        limit.set(Some(1_000_000));
        let start = Instant::now();
        assert_eq!(limit.reserve(500_000), None);
        assert_eq!(limit.reserve(500_000), Some(start + Duration::from_millis(500)));
        assert_eq!(limit.reserve(1), Some(start + Duration::from_secs(1)));
        assert!(limit.spend(1_000_000).unwrap() > start + Duration::from_secs(2));

        // Time nobody used is not saved up for a burst.
        tokio::time::advance(Duration::from_secs(60)).await;
        let later = Instant::now();
        assert_eq!(limit.reserve(1_000_000), None);
        assert_eq!(limit.reserve(1), Some(later + Duration::from_secs(1)));

        limit.set(None);
        assert_eq!(limit.reserve(1), None);
    }

    #[test]
    fn a_limit_is_never_too_slow_to_work() {
        let limit = SpeedLimit::new();
        limit.set(Some(1));
        assert_eq!(limit.rate.load(Ordering::Relaxed), SLOWEST);
    }
}
