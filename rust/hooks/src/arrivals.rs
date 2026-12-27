//! One session's hook calls, one at a time and in the order they arrived.
//!
//! A lock alone orders them by which task asked for it first, which is not the
//! order the requests came in once each runs in a task of its own.

use tokio::sync::oneshot;

/// The line of one session's calls.
#[derive(Debug, Default)]
pub struct Arrivals {
    last: Option<oneshot::Receiver<()>>,
}

/// A place in the line. The next call goes on when it is dropped.
#[derive(Debug)]
pub struct Place {
    before: Option<oneshot::Receiver<()>>,
    done: Option<oneshot::Sender<()>>,
}

impl Arrivals {
    /// Takes the next place. Call it where the request is read, before any
    /// task is spawned for it.
    pub fn arrive(&mut self) -> Place {
        let (done, last) = oneshot::channel();
        Place {
            before: self.last.replace(last),
            done: Some(done),
        }
    }
}

impl Place {
    /// Returns when every call that arrived earlier has ended.
    pub async fn turn(&mut self) {
        if let Some(before) = self.before.as_mut() {
            // Nothing is ever sent: the earlier place being dropped ends it.
            let _ = before.await;
            self.before = None;
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        // A call given up while still waiting keeps the ones behind it waiting.
        if let (Some(before), Some(done), Ok(runtime)) = (
            self.before.take(),
            self.done.take(),
            tokio::runtime::Handle::try_current(),
        ) {
            runtime.spawn(async move {
                let _ = before.await;
                drop(done);
            });
        }
    }
}
