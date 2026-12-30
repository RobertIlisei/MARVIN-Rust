//! How full a tab's context is (ADR-0022): what the model walked for its latest
//! answer, beside where the program compacts the conversation. Taken from the
//! events of a turn as they pass, so nobody reads a conversation again to know it.

use std::collections::HashMap;

use marvin_base::models;
use serde_json::{Value, json};

const DEFAULT_WINDOW: u64 = 200_000;

/// The bands of the app's status bar (`ContextUsageReader.band`): shares of the
/// window.
fn band(tokens: u64, window: u64) -> &'static str {
    let tenths = tokens.saturating_mul(10);
    match () {
        () if tenths < window.saturating_mul(2) => "healthy",
        () if tenths < window.saturating_mul(4) => "climbing",
        () if tenths < window.saturating_mul(7) => "high",
        () => "critical",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Load {
    tokens: u64,
    /// Where the conversation is compacted, or the model's window where that is
    /// smaller. Before the program reported either, a guess from the name.
    window: u64,
    model: String,
    compacting: bool,
    /// Where this turn compacts, as far as it is known.
    compacts_at: u64,
}

impl Load {
    /// From a session's record.
    fn of(kept: &Value, compacts_at: u64) -> Option<Self> {
        Some(Self {
            tokens: kept["tokens"].as_u64()?,
            window: kept["window"]
                .as_u64()
                .filter(|w| *w > 0)
                .unwrap_or(DEFAULT_WINDOW)
                .min(compacts_at),
            model: kept["model"].as_str().unwrap_or_default().into(),
            compacting: false,
            compacts_at,
        })
    }

    fn band(&self) -> &'static str {
        band(self.tokens, self.window)
    }

    /// Nothing before the first answer.
    fn row(&self) -> Option<Value> {
        (self.tokens > 0).then(|| {
            json!({"tokens": self.tokens, "window": self.window, "band": self.band(),
                "compacting": self.compacting})
        })
    }

    fn note(&mut self, event: &Value) {
        let text = |key: &str| event[key].as_str().unwrap_or_default();
        match (text("type"), text("subtype")) {
            ("system", "status") => self.compacting = text("status") == "compacting",
            ("system", "compact_boundary") => self.compacting = false,
            ("system", "marvin.context.baseline") => {
                if let Some(at) = event["autoCompactThreshold"].as_u64().filter(|n| *n > 0) {
                    self.compacts_at = at;
                    self.window = at;
                }
            }
            ("assistant", _) => {
                self.compacting = false;
                let usage = &event["message"]["usage"];
                let count = |key: &str| usage[key].as_u64().unwrap_or(0);
                // What is written to the cache is walked the next time.
                let walked = count("cache_read_input_tokens") + count("input_tokens");
                if walked > 0 {
                    self.tokens = walked;
                }
            }
            ("result", _) => {
                self.compacting = false;
                let reported = event["modelUsage"].as_object().into_iter().flatten();
                let window = reported.filter_map(|(_, of)| of["contextWindow"].as_u64());
                if let Some(window) = window.max().filter(|w| *w > 0) {
                    self.window = window.min(self.compacts_at);
                }
            }
            _ => {}
        }
    }
}

/// The running turns' contexts, by session.
#[derive(Debug)]
pub struct Contexts {
    running: HashMap<String, (String, Load)>,
    /// The window the program is told to compact at.
    compacts_at: u64,
}

impl Default for Contexts {
    fn default() -> Self {
        Self::new(u64::MAX)
    }
}

impl Contexts {
    pub fn new(compacts_at: u64) -> Self {
        Self {
            running: HashMap::new(),
            compacts_at,
        }
    }

    /// Goes on from what the last turn left. Another model has another window.
    pub fn start(&mut self, session: &str, turn: &str, model: &str, kept: Option<&Value>) {
        let kept = kept.and_then(|kept| Load::of(kept, self.compacts_at));
        let mut load = kept.unwrap_or(Load {
            tokens: 0,
            window: 0,
            model: String::new(),
            compacting: false,
            compacts_at: self.compacts_at,
        });
        if load.model != model {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let guess = models::context_window(model, None) as u64;
            load.window = guess.min(self.compacts_at);
            load.model = model.into();
        }
        self.running.insert(session.into(), (turn.into(), load));
    }

    fn of(&mut self, session: &str, turn: &str) -> Option<&mut Load> {
        let (running, load) = self.running.get_mut(session)?;
        (running == turn).then_some(load)
    }

    /// The new row, when an event changed what the user would see of it.
    pub fn note_event(&mut self, session: &str, turn: &str, event: &Value) -> Option<Value> {
        // A subagent has a context of its own.
        if event["parent_tool_use_id"].is_string() {
            return None;
        }
        let load = self.of(session, turn)?;
        let seen = |l: &Load| (l.tokens > 0, l.window, l.band(), l.compacting);
        let before = seen(load);
        load.note(event);
        (seen(load) != before).then(|| load.row())?
    }

    /// Of the running turn, else what the session's record kept.
    pub fn row(&self, session: &str, kept: Option<&Value>) -> Option<Value> {
        match self.running.get(session) {
            Some((_, load)) => load.row(),
            None => Load::of(kept?, self.compacts_at)?.row(),
        }
    }

    /// What the session's record keeps of a turn that ends.
    pub fn kept(&mut self, session: &str, turn: &str) -> Option<Value> {
        let load = self.of(session, turn)?;
        load.compacting = false;
        (load.tokens > 0)
            .then(|| json!({"tokens": load.tokens, "window": load.window, "model": load.model}))
    }

    pub fn finish(&mut self, session: &str, turn: &str) {
        if self.of(session, turn).is_some() {
            self.running.remove(session);
        }
    }
}
