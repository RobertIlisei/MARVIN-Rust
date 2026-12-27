//! One caller at a time per key; the next starts when the previous one is done,
//! whether it failed or not. In-process only.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

type Locks = HashMap<String, Arc<Mutex<()>>>;

static LOCKS: LazyLock<Mutex<Locks>> = LazyLock::new(Mutex::default);

pub fn with_keyed_lock<T>(key: &str, f: impl FnOnce() -> T) -> T {
    let lock = LOCKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key.to_string())
        .or_default()
        .clone();
    let result = {
        let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
        f()
    };
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    // Two owners left: the map and this caller, so nobody is waiting.
    if Arc::strong_count(&lock) == 2 {
        locks.remove(key);
    }
    result
}

/// Everything that starts, closes or moves one chat tab.
pub fn session_lock_key(marvin_session_id: &str) -> String {
    format!("session:{marvin_session_id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn one_holder_per_key() {
        let inside = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..50 {
                        with_keyed_lock("k", || {
                            assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0);
                            std::thread::yield_now();
                            inside.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                });
            }
        });
        assert_eq!(session_lock_key("a"), "session:a");
    }
}
