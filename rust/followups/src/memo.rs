//! The watch's memory of git answers: an old answer is handed out at once and
//! a newer one is fetched behind it; only a first answer, or one whose
//! signature changed, is waited for. `peek` reads while one is on its way.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};

use crate::lock;

const MEMO_MAX: usize = 512;

struct Entry<T> {
    at: i64,
    sig: String,
    value: Option<T>,
    refreshing: bool,
}

struct Held<T> {
    entry: tokio::sync::Mutex<Entry<T>>,
    /// The last value, readable while `entry` is held for a new one.
    last: Mutex<Option<T>>,
}

type Slot<T> = Arc<Held<T>>;

struct Keys<T> {
    slots: HashMap<String, Slot<T>>,
    /// Oldest use first.
    order: VecDeque<String>,
}

pub(crate) struct Memo<T> {
    keys: Mutex<Keys<T>>,
}

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Self {
            keys: Mutex::new(Keys {
                slots: HashMap::new(),
                order: VecDeque::new(),
            }),
        }
    }
}

impl<T: Clone + Send + 'static> Memo<T> {
    fn slot(&self, key: &str) -> Slot<T> {
        let mut keys = lock(&self.keys);
        keys.order.retain(|k| k != key);
        keys.order.push_back(key.to_string());
        let slot = keys
            .slots
            .entry(key.to_string())
            .or_insert_with(|| {
                Arc::new(Held {
                    entry: tokio::sync::Mutex::new(Entry {
                        at: 0,
                        sig: String::new(),
                        value: None,
                        refreshing: false,
                    }),
                    last: Mutex::new(None),
                })
            })
            .clone();
        while keys.order.len() > MEMO_MAX {
            if let Some(oldest) = keys.order.pop_front() {
                keys.slots.remove(&oldest);
            }
        }
        slot
    }

    pub(crate) fn peek(&self, key: &str) -> Option<T> {
        let slot = lock(&self.keys).slots.get(key).cloned()?;
        lock(&slot.last).clone()
    }

    pub(crate) fn forget(&self, key: &str) {
        let mut keys = lock(&self.keys);
        keys.slots.remove(key);
        keys.order.retain(|k| k != key);
    }

    /// Drops what is about a folder that is gone. The key starts with it.
    pub(crate) fn prune(&self) {
        let mut keys = lock(&self.keys);
        let gone: Vec<String> = keys
            .slots
            .keys()
            .filter(|k| !std::path::Path::new(k.split('\0').next().unwrap_or_default()).exists())
            .cloned()
            .collect();
        for key in gone {
            keys.slots.remove(&key);
            keys.order.retain(|k| *k != key);
        }
    }

    pub(crate) async fn get<F>(
        &self,
        key: &str,
        sig: &str,
        now: i64,
        stale: impl FnOnce(i64) -> bool,
        compute: F,
    ) -> T
    where
        F: Future<Output = T> + Send + 'static,
    {
        let slot = self.slot(key);
        let mut entry = slot.entry.lock().await;
        if let Some(value) = entry.value.clone()
            && entry.sig == sig
        {
            if !entry.refreshing && stale(entry.at) {
                entry.refreshing = true;
                let (slot, sig) = (slot.clone(), sig.to_string());
                tokio::spawn(async move {
                    let value = compute.await;
                    *lock(&slot.last) = Some(value.clone());
                    let mut entry = slot.entry.lock().await;
                    *entry = Entry {
                        at: now,
                        sig,
                        value: Some(value),
                        refreshing: false,
                    };
                });
            }
            return value;
        }
        let value = compute.await;
        entry.at = now;
        entry.sig = sig.to_string();
        entry.value = Some(value.clone());
        *lock(&slot.last) = Some(value.clone());
        value
    }
}
