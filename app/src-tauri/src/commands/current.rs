//! Long-running reads of which there is one at a time: starting another, or
//! stopping, cancels the one under way.

use std::{marker::PhantomData, sync::Mutex};

use azure_blob_core::storage::CancelToken;

/// The `Job` under way; the type only tells one kind from another.
pub struct Current<Job>(Mutex<CancelToken>, PhantomData<fn() -> Job>);

impl<Job> Default for Current<Job> {
    fn default() -> Self {
        Self(Mutex::default(), PhantomData)
    }
}

impl<Job> Current<Job> {
    /// Cancel the one under way; the token is for the one that follows.
    pub fn replace(&self) -> CancelToken {
        let new = CancelToken::new();
        std::mem::replace(&mut *self.0.lock().expect("current job lock"), new.clone()).cancel();
        new
    }
}
