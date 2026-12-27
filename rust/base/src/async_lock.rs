//! `keyed-lock.ts` for work that waits: one holder per key, served in the order
//! they asked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{Mutex as Turn, OwnedMutexGuard};

type Map = Arc<Mutex<HashMap<String, Arc<Turn<()>>>>>;

#[derive(Default, Clone)]
pub struct Locks {
    keys: Map,
}

impl Locks {
    pub async fn hold(&self, key: &str) -> LockGuard {
        let turn = self
            .keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.to_string())
            .or_default()
            .clone();
        // Made before the wait, so that a caller who gives up leaves no entry.
        let mut guard = LockGuard {
            held: None,
            turn: Some(turn.clone()),
            key: key.to_string(),
            keys: self.keys.clone(),
        };
        guard.held = Some(turn.lock_owned().await);
        guard
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

#[must_use = "the lock is released when this is dropped"]
pub struct LockGuard {
    held: Option<OwnedMutexGuard<()>>,
    turn: Option<Arc<Turn<()>>>,
    key: String,
    keys: Map,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        self.held = None;
        self.turn = None;
        // Only the map's own handle is left: nobody holds or waits.
        if keys
            .get(&self.key)
            .is_some_and(|turn| Arc::strong_count(turn) == 1)
        {
            keys.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn first_come_first_served_and_nothing_left_behind() {
        let locks = Locks::default();
        let order = Arc::new(Mutex::new(Vec::new()));
        let first = locks.hold("k").await;
        let mut waiting = Vec::new();
        for i in 0..5 {
            let (locks, order) = (locks.clone(), order.clone());
            waiting.push(tokio::spawn(async move {
                let _held = locks.hold("k").await;
                order.lock().expect("order").push(i);
                tokio::time::sleep(Duration::from_millis(5 - i)).await;
            }));
            tokio::task::yield_now().await;
        }
        let gave_up = tokio::time::timeout(Duration::from_millis(1), locks.hold("k")).await;
        assert!(gave_up.is_err());
        let other = locks.hold("other").await;
        drop(other);
        drop(first);
        for task in waiting {
            task.await.expect("task");
        }
        assert_eq!(*order.lock().expect("order"), [0, 1, 2, 3, 4]);
        assert_eq!(locks.len(), 0);
    }
}
