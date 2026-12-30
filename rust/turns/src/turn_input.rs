//! `turn-input.ts`: the messages a running turn still takes.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

#[derive(Default)]
struct State {
    queue: VecDeque<String>,
    closed: bool,
    unconsumed: Vec<String>,
    /// Handed to the runner and not yet proven written.
    in_flight: Option<String>,
    handed_out: bool,
    injected: usize,
}

#[derive(Default)]
pub struct TurnInput {
    state: Mutex<State>,
    changed: Notify,
}

impl TurnInput {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// False once the turn takes no more.
    pub fn push(&self, text: &str) -> bool {
        self.push_after(text, || Ok::<(), ()>(())) == Ok(true)
    }

    /// `write` runs only when the turn still takes the message, and in one step
    /// with it: a closed turn writes nothing, and what could not be written is
    /// not taken.
    pub fn push_after<E>(
        &self,
        text: &str,
        write: impl FnOnce() -> Result<(), E>,
    ) -> Result<bool, E> {
        let mut state = self.lock();
        if state.closed {
            return Ok(false);
        }
        write()?;
        state.queue.push_back(text.into());
        drop(state);
        self.changed.notify_one();
        Ok(true)
    }

    pub fn close(&self) {
        let mut state = self.lock();
        if state.closed {
            return;
        }
        state.closed = true;
        let in_flight = state.in_flight.take();
        state.unconsumed.extend(in_flight);
        let queue = std::mem::take(&mut state.queue);
        state.unconsumed.extend(queue);
        drop(state);
        self.changed.notify_one();
    }

    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    pub fn pending(&self) -> usize {
        self.lock().queue.len()
    }

    /// How many messages the runner is known to have written.
    pub fn injected(&self) -> usize {
        self.lock().injected
    }

    /// What no turn got, once.
    pub fn drain_unconsumed(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().unconsumed)
    }

    /// The next message to write, or nothing when the input is closed. Asking
    /// for it says the one before was written, so there is one reader, and it
    /// asks again only after a write that worked.
    pub async fn next(&self) -> Option<String> {
        {
            let mut state = self.lock();
            if std::mem::take(&mut state.handed_out) {
                state.in_flight = None;
                state.injected += 1;
            }
        }
        loop {
            {
                let mut state = self.lock();
                if let Some(next) = state.queue.pop_front() {
                    state.in_flight = Some(next.clone());
                    state.handed_out = true;
                    return Some(next);
                }
                if state.closed {
                    return None;
                }
            }
            self.changed.notified().await;
        }
    }
}
