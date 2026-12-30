//! Tells the user when a longer batch of transfers is over and they are
//! looking elsewhere.

use std::time::Duration;

use tokio::time::Instant;

use super::Status;

#[cfg(target_os = "macos")]
pub fn show(_: &tauri::AppHandle, title: &str, body: &str) {
    super::notify_mac::show(title, body);
}

#[cfg(not(target_os = "macos"))]
pub fn show(app: &tauri::AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

/// Not worth a notification when it took less.
const LONG: Duration = Duration::from_secs(10);

/// What happened since the queue was last empty.
#[derive(Default)]
pub struct Batch {
    since: Option<Instant>,
    completed: usize,
    failed: usize,
    /// The file that ended last.
    last: String,
}

impl Batch {
    pub fn started(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }

    pub fn ended(&mut self, status: Status, name: &str) {
        match status {
            Status::Completed => self.completed += 1,
            Status::Failed => self.failed += 1,
            _ => return,
        }
        self.last = name.rsplit('/').next().unwrap_or(name).to_string();
    }

    /// The queue is empty: start a new batch. Returns what to say about this
    /// one, if anything.
    pub fn close(&mut self) -> Option<String> {
        let Self { since, completed, failed, last } = std::mem::take(self);
        if since?.elapsed() < LONG {
            return None;
        }
        let transfers = |n: usize| if n == 1 { "1 transfer".to_string() } else { format!("{n} transfers") };
        match (completed, failed) {
            (0, 0) => None,
            (1, 0) => Some(format!("{last} is done.")),
            (0, 1) => Some(format!("{last} failed.")),
            (n, 0) => Some(format!("{} finished.", transfers(n))),
            (n, f) => Some(format!("{} finished, {f} failed.", transfers(n))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn speaks_up_once_and_only_for_long_batches() {
        let mut b = Batch::default();
        assert_eq!(b.close(), None);
        b.started();
        b.ended(Status::Completed, "a/quick.txt");
        assert_eq!(b.close(), None);

        let mut say = async |ends: &[Status]| {
            b.started();
            tokio::time::advance(LONG).await;
            for s in ends {
                b.ended(*s, "dir/report.pdf");
            }
            b.close()
        };
        use Status::{Cancelled, Completed, Failed, Paused};
        assert_eq!(say(&[Completed]).await.as_deref(), Some("report.pdf is done."));
        assert_eq!(say(&[Failed, Cancelled]).await.as_deref(), Some("report.pdf failed."));
        assert_eq!(say(&[Completed, Completed]).await.as_deref(), Some("2 transfers finished."));
        assert_eq!(say(&[Completed, Failed]).await.as_deref(), Some("1 transfer finished, 1 failed."));
        assert_eq!(say(&[Paused, Cancelled]).await, None);
    }
}
