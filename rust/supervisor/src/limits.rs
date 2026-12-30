//! The acts of the last ten minutes, stored (step 2.5 of the mandate plan):
//! without it a restart would empty the rates and let the same act happen
//! again. One file per project, `acts.json`, with the time, the tab and what
//! was done as a digest or an id, never its text.

use marvin_base::{fsx, json};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::policy::{Act, Limiter};
use crate::util::{lock, warn, write_private};

const FILE: &str = "acts.json";

fn read(kept: &Value, now: i64) -> Option<Vec<Act>> {
    let one = |a: &Value| {
        Some((
            // A clock that went back must not hold a tab for longer.
            a["at"].as_i64()?.min(now),
            a["tab"].as_str()?.to_string(),
            a["key"].as_str()?.to_string(),
        ))
    };
    kept["acts"].as_array()?.iter().map(one).collect()
}

impl Supervisor {
    /// Reads a project's acts once per engine. Unreadable: nobody knows what
    /// was done, so nothing is done until all of it is old.
    fn recall_acts(&self, limiter: &mut Limiter, project: &str, now: i64) {
        if limiter.knows(project) {
            return;
        }
        let Some(dir) = self.dir(project) else { return };
        let acts = match fsx::read_text(&dir.join(FILE)) {
            Ok(text) => json::parse(&text).and_then(|kept| read(&kept, now)),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        if acts.is_none() {
            warn(&format!(
                "[supervisor] the acts of {project} cannot be read; none for ten minutes"
            ));
        }
        limiter.load(project, acts, now);
    }

    /// Counts one act against the caps, or says why it is one too many. An act
    /// that cannot be written down does not happen.
    pub(crate) fn count_act(
        &self,
        project: &str,
        tab: &str,
        key: &str,
        wake_acts: u64,
        caps: &Value,
    ) -> Result<(), String> {
        let now = self.now_ms();
        let mut limiter = lock(&self.limiter);
        self.recall_acts(&mut limiter, project, now);
        limiter.check(project, tab, key, wake_acts, caps, now)?;
        limiter.record(project, tab, key, now);
        let acts: Vec<Value> = limiter
            .acts(project)
            .iter()
            .map(|(at, tab, key)| json!({"at": at, "tab": tab, "key": key}))
            .collect();
        self.ensure_dir(project)
            .and_then(|dir| {
                let kept = json!({"version": 1, "acts": acts});
                write_private(&dir.join(FILE), &kept, Value::is_object)
            })
            .map_err(|why| format!("the act could not be counted, so it was not done: {why}"))
    }
}
