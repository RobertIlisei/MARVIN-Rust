//! `turn-end.ts`: when the program's work is over, and what to do when it says
//! nothing more. Time is passed in; the runner sleeps until [`TurnEnd::next_due`].

use std::sync::Arc;
use std::time::Duration;

use marvin_base::js;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::background::{Bound, Ledger, tasks_of};
use crate::turn_input::TurnInput;

pub const SETTLE: Duration = Duration::from_secs(2);
pub const PREAMBLE_GRACE: Duration = Duration::from_secs(60);
pub const RESUMED: Duration = Duration::from_secs(5 * 60);
pub const CUT_SHORT_MESSAGE: &str = "MARVIN ended this turn while work was still running. A tool call refused at its end was not refused by the user.";

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub settle: Duration,
    pub preamble: Duration,
    pub watchdog: Duration,
    pub resumed: Duration,
    pub drain: Duration,
}

impl Limits {
    /// `MARVIN_RESULT_WATCHDOG_MS` and `MARVIN_BACKGROUND_DRAIN_MAX_MS`.
    pub fn from_variables(watchdog: Option<&str>, drain: Option<&str>) -> Self {
        let millis = |v: Option<&str>, default: u64| {
            let n = v.map(js::number).filter(|n| n.is_finite() && *n > 0.0);
            Duration::from_millis(n.map_or(default, |n| n as u64))
        };
        Self {
            settle: SETTLE,
            preamble: PREAMBLE_GRACE,
            watchdog: millis(watchdog, 5_000),
            resumed: RESUMED,
            drain: millis(drain, 15 * 60_000),
        }
    }
}

/// A `result` that only reports a background task before the prompt was read.
pub fn is_preamble_result(
    num_turns: Option<f64>,
    saw_assistant: bool,
    saw_task_notification: bool,
) -> bool {
    num_turns == Some(0.0) && !saw_assistant && saw_task_notification
}

#[derive(Debug, Clone, Copy)]
enum Which {
    Settle,
    Preamble,
    Watchdog,
    Resumed,
    Drain,
}

/// A telemetry line: its kind and fields.
pub type Log = Box<dyn FnMut(&str, Value) + Send>;

pub struct TurnEnd {
    input: Arc<TurnInput>,
    ledger: Ledger,
    log: Log,
    drain_limit: Duration,

    owed: bool,
    prompted: bool,
    injected: usize,
    saw_assistant: bool,
    saw_task_notification: bool,

    closed: bool,
    resumed: bool,
    tool_after_close: bool,
    drain_fired: bool,
    agent_silenced: bool,
    abort: bool,

    settle: Bound,
    preamble: Bound,
    watchdog: Bound,
    resumed_bound: Bound,
    drain: Bound,
}

fn has_tool_use(event: &Value) -> bool {
    event
        .pointer("/message/content")
        .and_then(Value::as_array)
        .is_some_and(|blocks| {
            blocks
                .iter()
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        })
}

impl TurnEnd {
    pub fn new(input: Arc<TurnInput>, limits: Limits, log: Log) -> Self {
        Self {
            input,
            ledger: Ledger::default(),
            log,
            drain_limit: limits.drain,
            owed: false,
            prompted: false,
            injected: 0,
            saw_assistant: false,
            saw_task_notification: false,
            closed: false,
            resumed: false,
            tool_after_close: false,
            drain_fired: false,
            agent_silenced: false,
            abort: false,
            settle: Bound::new(limits.settle),
            preamble: Bound::new(limits.preamble),
            watchdog: Bound::new(limits.watchdog),
            resumed_bound: Bound::new(limits.resumed),
            drain: Bound::new(limits.drain),
        }
    }

    /// The turn's result is in: an error from here on does not fail it.
    pub fn captured(&self) -> bool {
        self.closed || self.drain_fired || self.settle.armed()
    }

    pub fn cut_short(&self) -> Option<&'static str> {
        (self.resumed || self.tool_after_close || self.agent_silenced).then_some(CUT_SHORT_MESSAGE)
    }

    /// The runner is to kill the program.
    pub fn abort_requested(&self) -> bool {
        self.abort
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub fn on_event(&mut self, event: &Value, now: Instant) {
        if let Some(tasks) = tasks_of(event) {
            self.ledger.replace(tasks);
        }
        let text = |key| event.get(key).and_then(Value::as_str);
        let (kind, subtype) = (text("type"), text("subtype"));
        let init = kind == Some("system") && subtype == Some("init");
        let assistant = kind == Some("assistant");
        let main_message = assistant && !marvin_base::json::truthy(event.get("parent_tool_use_id"));
        if kind == Some("system") && subtype == Some("task_notification") {
            if !self.saw_assistant {
                self.saw_task_notification = true;
            }
            self.owe();
        }
        self.note_injections();
        if assistant {
            self.saw_assistant = true;
        }
        if init && self.owed {
            self.prompted = true;
        }
        if main_message && self.prompted {
            self.owed = false;
            self.prompted = false;
        }

        if init || main_message {
            self.settle.clear();
            self.preamble.clear();
            if self.closed {
                self.resumed = true;
                if main_message && has_tool_use(event) {
                    self.tool_after_close = true;
                }
                self.watchdog.clear();
                self.resumed_bound.arm(now);
            }
        }
        self.watchdog.touch(now);
        self.resumed_bound.touch(now);
        if self.drain.armed() {
            if self.ledger.has_live() {
                self.drain.touch(now);
            } else {
                self.drain.clear();
                if self.closed && !self.resumed_bound.armed() {
                    self.watchdog.arm(now);
                }
            }
        }
    }

    pub fn on_result(&mut self, event: &Value, now: Instant) {
        if self.closed {
            self.resumed = false;
            self.resumed_bound.clear();
            self.watchdog.arm(now);
            return;
        }
        if self.input.pending() > 0 {
            return;
        }
        let num_turns = event.get("num_turns").and_then(Value::as_f64);
        if is_preamble_result(num_turns, self.saw_assistant, self.saw_task_notification) {
            (self.log)("runagent.result.preamble", json!({}));
            self.preamble.arm(now);
            return;
        }
        if self.ledger.has_live() {
            let fields = json!({"live": self.ledger.live(), "tasks": self.ledger.describe()});
            (self.log)("runagent.result.deferred", fields);
            self.drain.arm(now);
            return;
        }
        if self.owed {
            self.settle.arm(now);
            return;
        }
        self.close(now);
    }

    fn bound(&mut self, which: Which) -> &mut Bound {
        match which {
            Which::Settle => &mut self.settle,
            Which::Preamble => &mut self.preamble,
            Which::Watchdog => &mut self.watchdog,
            Which::Resumed => &mut self.resumed_bound,
            Which::Drain => &mut self.drain,
        }
    }

    fn earliest(&self) -> Option<(Instant, Which)> {
        [
            (self.settle.due(), Which::Settle),
            (self.preamble.due(), Which::Preamble),
            (self.watchdog.due(), Which::Watchdog),
            (self.resumed_bound.due(), Which::Resumed),
            (self.drain.due(), Which::Drain),
        ]
        .into_iter()
        .filter_map(|(due, which)| Some((due?, which)))
        .min_by_key(|(due, _)| *due)
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.earliest().map(|(due, _)| due)
    }

    /// Runs what is due at `now`.
    pub fn fire(&mut self, now: Instant) {
        while let Some((due, which)) = self.earliest().filter(|(due, _)| *due <= now) {
            debug_assert!(due <= now);
            if !self.bound(which).expired(now) {
                continue;
            }
            match which {
                Which::Settle | Which::Preamble => self.close_if_idle(which, now),
                Which::Watchdog | Which::Resumed => self.force_end(now),
                Which::Drain => self.drained(),
            }
        }
    }

    pub fn dispose(&mut self) {
        for which in [
            Which::Settle,
            Which::Preamble,
            Which::Watchdog,
            Which::Resumed,
            Which::Drain,
        ] {
            self.bound(which).clear();
        }
    }

    fn owe(&mut self) {
        self.owed = true;
        self.prompted = false;
    }

    fn note_injections(&mut self) -> bool {
        let injected = self.input.injected();
        if injected == self.injected {
            return false;
        }
        self.injected = injected;
        self.owe();
        true
    }

    fn close_if_idle(&mut self, which: Which, now: Instant) {
        if self.ledger.has_live() {
            self.drain.arm(now);
        } else if self.note_injections() || self.input.pending() > 0 {
            self.bound(which).arm(now);
        } else {
            self.close(now);
        }
    }

    fn close(&mut self, now: Instant) {
        self.closed = true;
        self.drain.clear();
        self.input.close();
        self.watchdog.arm(now);
    }

    fn force_end(&mut self, now: Instant) {
        if self.ledger.has_live() {
            self.drain.arm(now);
            return;
        }
        let fields = json!({
            "note": "no event and no exit after the last result; force-aborted",
            "resumed": self.resumed,
        });
        (self.log)("runagent.watchdog", fields);
        self.abort = true;
    }

    fn drained(&mut self) {
        self.drain_fired = true;
        self.agent_silenced = self.ledger.has_live_agent();
        let note = format!(
            "no event for {} s after a deferred result with a task still live; force-aborted",
            (self.drain_limit.as_millis() + 500) / 1000
        );
        let fields = json!({"note": note, "tasks": self.ledger.describe()});
        (self.log)("runagent.bgdrain", fields);
        self.abort = true;
    }
}
