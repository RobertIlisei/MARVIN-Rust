//! The most one classification may do.
//!
//! Counted in steps of work, in things read out and kept, and in files asked
//! about, never in time: the same command gets the same answer on every machine
//! and every run. Past the budget the readers stop where they are, and whoever
//! asked answers as for a command too long to follow. What was found before
//! then still stands; nothing is allowed on what was left unread.
//!
//! The counters are a thread's own and live only inside [`classifying`], which
//! runs a closure to its end: nothing can await between, and a panic closes it.
//! Outside it there is no budget. Every text is counted in UTF-16 units, as the
//! original counts it, so that both answer the same at the edge.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Characters and words the shell readers may go over.
pub const MAX_STEPS: usize = 6_000_000;
/// Commands, words and places kept from the reading.
pub const MAX_HELD: usize = 200_000;
/// Files asked about on disk, each counted once.
pub const MAX_LOOKUPS: usize = 2_000;

/// The reason given where a command cannot be read to its end.
pub const TOO_MUCH_TO_READ: &str = "This command has too many parts to check: it was not read to its end, so nothing says it is safe. Split it into smaller commands.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Work {
    pub steps: usize,
    pub held: usize,
    pub lookups: usize,
}

/// A reading kept for the next question about the same text, and its cost.
struct Kept {
    key: String,
    value: Rc<dyn Any>,
    steps: usize,
    held: usize,
}

#[derive(Default)]
struct Meter {
    open: usize,
    done: Work,
    asked: HashMap<String, Rc<dyn Any>>,
    readings: HashMap<&'static str, Kept>,
}

impl Meter {
    fn spent(&self) -> bool {
        self.open > 0
            && (self.done.steps > MAX_STEPS
                || self.done.held > MAX_HELD
                || self.done.lookups > MAX_LOOKUPS)
    }
}

thread_local! {
    static METER: RefCell<Meter> = RefCell::default();
}

fn meter<T>(with: impl FnOnce(&mut Meter) -> T) -> T {
    METER.with_borrow_mut(with)
}

struct Open;

impl Open {
    fn new() -> Self {
        meter(|m| {
            if m.open == 0 {
                m.done = Work::default();
            }
            m.open += 1;
        });
        Open
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        meter(|m| {
            m.open -= 1;
            if m.open == 0 {
                m.asked.clear();
                m.readings.clear();
            }
        });
    }
}

/// Runs one classification under one budget; one inside another shares it.
pub fn classifying<T>(run: impl FnOnce() -> T) -> T {
    let _open = Open::new();
    run()
}

/// Counts `n` steps; false once the budget is gone.
pub fn charge(n: usize) -> bool {
    meter(|m| {
        if m.open > 0 {
            m.done.steps = m.done.steps.saturating_add(n);
        }
        !m.spent()
    })
}

/// Counts `n` things about to be kept; false when there is no room for them.
pub fn hold(n: usize) -> bool {
    meter(|m| {
        if m.open > 0 {
            m.done.held = m.done.held.saturating_add(n);
        }
        !m.spent()
    })
}

pub fn out_of_work() -> bool {
    meter(|m| m.spent())
}

/// What this classification has used so far.
pub fn work_done() -> Work {
    meter(|m| m.done)
}

/// A question to the disk, asked once per classification; `refused` once there
/// have been too many.
pub(crate) fn lookup<T: Clone + 'static>(key: String, ask: impl FnOnce() -> T, refused: T) -> T {
    let known = meter(|m| {
        if m.open == 0 {
            return None;
        }
        if let Some(answer) = m.asked.get(&key).and_then(|a| a.downcast_ref::<T>()) {
            return Some(answer.clone());
        }
        m.done.lookups += 1;
        (m.done.lookups > MAX_LOOKUPS).then(|| refused.clone())
    });
    if let Some(answer) = known {
        return answer;
    }
    let answer = ask();
    meter(|m| {
        if m.open > 0 {
            m.asked.insert(key, Rc::new(answer.clone()));
        }
    });
    answer
}

/// The last reading of each `reader`, for the next question about the same text.
/// It costs again what it cost the first time, and one cut short is not kept.
pub(crate) fn remembered<T: 'static, E>(
    reader: &'static str,
    key: String,
    read: impl FnOnce() -> Result<T, E>,
) -> Result<Rc<T>, E> {
    let kept = meter(|m| {
        let kept = m.readings.get(reader).filter(|k| k.key == key)?;
        let (value, steps, held) = (kept.value.clone(), kept.steps, kept.held);
        m.done.steps = m.done.steps.saturating_add(steps);
        m.done.held = m.done.held.saturating_add(held);
        value.downcast::<T>().ok()
    });
    if let Some(value) = kept {
        return Ok(value);
    }
    let before = work_done();
    let value = Rc::new(read()?);
    meter(|m| {
        if m.open == 0 {
            return;
        }
        if m.spent() {
            m.readings.remove(reader);
        } else {
            let kept = Kept {
                key,
                value: value.clone(),
                steps: m.done.steps - before.steps,
                held: m.done.held - before.held,
            };
            m.readings.insert(reader, kept);
        }
    });
    Ok(value)
}
