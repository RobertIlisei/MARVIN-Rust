//! The acts of the last ten minutes, stored (step 2.5 of the mandate plan):
//! without it a restart would empty the rates and let the same act happen
//! again. One file per project, `acts.json`, with the time, the tab and what
//! was done as a digest or an id, never its text.

use marvin_base::{fsx, json};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::policy::{Act, Asking, Limiter, Over};
use crate::util::{lock, str_of, warn, write_private};

const FILE: &str = "acts.json";

fn read(kept: &Value, now: i64) -> Option<(Vec<Act>, Vec<i64>)> {
    let one = |a: &Value| {
        Some((
            // A clock that went back must not hold a tab for longer.
            a["at"].as_i64()?.min(now),
            a["tab"].as_str()?.to_string(),
            a["key"].as_str()?.to_string(),
        ))
    };
    let acts = kept["acts"]
        .as_array()?
        .iter()
        .map(one)
        .collect::<Option<_>>()?;
    let refused = kept["refused"].as_array().into_iter().flatten();
    Some((
        acts,
        refused
            .filter_map(Value::as_i64)
            .map(|at| at.min(now))
            .collect(),
    ))
}

impl Supervisor {
    /// Reads a project's acts once per engine. Unreadable: nobody knows what
    /// was done, so nothing is done until all of it is old.
    fn recall_acts(&self, limiter: &mut Limiter, project: &str, now: i64) {
        if limiter.knows(project) {
            return;
        }
        let Some(dir) = self.dir(project) else { return };
        let kept = match fsx::read_text(&dir.join(FILE)) {
            Ok(text) => json::parse(&text).and_then(|kept| read(&kept, now)),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Some(Default::default()),
            Err(_) => None,
        };
        if kept.is_none() {
            warn(&format!(
                "[supervisor] the acts of {project} cannot be read; none for ten minutes"
            ));
        }
        limiter.load(project, kept, now);
    }

    fn keep_acts(&self, limiter: &Limiter, project: &str) -> Result<(), String> {
        let acts: Vec<Value> = limiter
            .acts(project)
            .iter()
            .map(|(at, tab, key)| json!({"at": at, "tab": tab, "key": key}))
            .collect();
        let dir = self.ensure_dir(project)?;
        let kept = json!({"version": 1, "acts": acts, "refused": limiter.refused(project)});
        write_private(&dir.join(FILE), &kept, Value::is_object)
    }

    /// Counts one act against the caps, or says why it is one too many. An act
    /// that cannot be written down does not happen.
    pub(crate) fn count_act(
        &self,
        project: &str,
        tab: &str,
        key: &str,
        asking: Asking,
        caps: &Value,
    ) -> Result<(), Over> {
        let now = self.now_ms();
        let mut limiter = lock(&self.limiter);
        self.recall_acts(&mut limiter, project, now);
        limiter.check(project, tab, key, asking, caps, now)?;
        limiter.record(project, tab, key, now);
        self.keep_acts(&limiter, project).map_err(|why| Over {
            why: format!("the act could not be counted, so it was not done: {why}"),
            until: None,
        })
    }

    /// The user has handed over what the supervisor could only propose for this
    /// tab: doing it now is not the same act twice.
    pub(crate) fn may_do_proposed(&self, project: &str, tab: &str, lines: &[Value]) {
        let proposed = lines
            .iter()
            .filter(|l| l["tab"] == tab && l["decision"] == "propose");
        let mut limiter = lock(&self.limiter);
        let now = self.now_ms();
        self.recall_acts(&mut limiter, project, now);
        for l in proposed {
            let of = l["toolUseId"].as_str().or(l["argsDigest"].as_str());
            let key = format!("{}:{}", str_of(l, "verb"), of.unwrap_or_default());
            limiter.forget(project, tab, &key);
        }
        if let Err(why) = self.keep_acts(&limiter, project) {
            warn(&format!(
                "[supervisor] a proposal still counts as done: {why}"
            ));
        }
    }

    /// A counted act that was refused after all.
    pub(crate) fn take_act_back(&self, project: &str, tab: &str, key: &str) {
        let mut limiter = lock(&self.limiter);
        limiter.take_back(project, tab, key, self.now_ms());
        if let Err(why) = self.keep_acts(&limiter, project) {
            warn(&format!("[supervisor] a refused try was not noted: {why}"));
        }
    }
}
