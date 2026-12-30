//! How many tabs may work at once (step 4.2 of the mandate plan): a tab whose
//! turn runs, or is being started. Beside the queue's cap, which counts the
//! tabs that are open. A tab may be of a kind of work, and a kind may have a
//! limit of its own; MARVIN knows no names of kinds, the user gives them.
//!
//! The user's own messages never wait: they do not come through here.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Weak};

use marvin_base::{fsx, js, json};
use marvin_followups::wakeups::Places;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::queue::{MAX_QUEUE_CAP, entry_id};
use crate::rights::Right;
use crate::util::{lock, write_private};

const FILE: &str = "places.json";
const MAX_KINDS: usize = 20;
/// The key of a tab's record that says which kind of work it is.
pub(crate) const KIND_KEY: &str = "workKind";

/// `None`: no limit.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Limits {
    pub working: Option<u64>,
    pub kinds: BTreeMap<String, u64>,
}

fn read(raw: &Value) -> Option<Limits> {
    let number = |v: &Value| v.as_u64().filter(|n| *n <= MAX_QUEUE_CAP);
    let working = match &raw["working"] {
        Value::Null => None,
        v => Some(number(v)?),
    };
    let kinds = raw["kinds"]
        .as_object()?
        .iter()
        .map(|(name, v)| Some((name.clone(), number(v)?)))
        .collect::<Option<_>>()?;
    Some(Limits { working, kinds })
}

/// What may still start: the places taken in all and by kind.
struct Room<'a> {
    limits: &'a Limits,
    tabs: HashSet<String>,
    kinds: BTreeMap<String, u64>,
}

impl Room<'_> {
    /// Why this one may not start, or it takes its place.
    fn take(&mut self, tab: &str, kind: Option<&str>) -> Result<(), String> {
        if self.tabs.contains(tab) {
            return Ok(());
        }
        let working = self.tabs.len() as u64;
        if let Some(limit) = self.limits.working.filter(|l| working >= *l) {
            let s = if working == 1 { "" } else { "s" };
            return Err(format!(
                "{working} tab{s} working or next in line, limit {limit}"
            ));
        }
        if let Some(kind) = kind {
            let taken = self.kinds.get(kind).copied().unwrap_or(0);
            if let Some(limit) = self.limits.kinds.get(kind).filter(|l| taken >= **l) {
                return Err(format!(
                    "{taken} of the kind \"{kind}\" working or next in line, limit {limit}"
                ));
            }
        }
        self.put(tab, kind);
        Ok(())
    }

    fn put(&mut self, tab: &str, kind: Option<&str>) {
        if self.tabs.insert(tab.into())
            && let Some(kind) = kind
        {
            *self.kinds.entry(kind.into()).or_default() += 1;
        }
    }
}

pub(crate) struct Gate(pub(crate) Weak<Supervisor>);

impl Places for Gate {
    fn granted(&self, project: &str, starting: &[String], line: &[String]) -> Vec<bool> {
        let Some(s) = self.0.upgrade() else {
            return vec![false; line.len()];
        };
        let limits = s.limits_of(project);
        if limits == Limits::default() {
            return vec![true; line.len()];
        }
        let mut room = s.room(project, &limits, starting);
        line.iter()
            .map(|tab| room.take(tab, s.kind_of(project, tab).as_deref()).is_ok())
            .collect()
    }
}

impl Supervisor {
    pub(crate) fn guard_places(self: &Arc<Self>) {
        self.followups
            .wakeups
            .set_places(Arc::new(Gate(Arc::downgrade(self))));
    }

    /// Limits that are there and cannot be read: one tab at a time.
    pub fn limits_of(&self, project: &str) -> Limits {
        let Some(dir) = self.dir(project) else {
            return Limits::default();
        };
        let kept = match fsx::read_text(&dir.join(FILE)) {
            Ok(text) => json::parse(&text).as_ref().and_then(read),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Some(Limits::default()),
            Err(_) => None,
        };
        kept.unwrap_or(Limits {
            working: Some(1),
            kinds: BTreeMap::new(),
        })
    }

    pub(crate) fn kind_of(&self, project: &str, tab: &str) -> Option<String> {
        self.meta(project, tab)?
            .get(KIND_KEY)?
            .as_str()
            .map(str::to_string)
    }

    fn room<'a>(&self, project: &str, limits: &'a Limits, starting: &[String]) -> Room<'a> {
        let mut room = Room {
            limits,
            tabs: HashSet::new(),
            kinds: BTreeMap::new(),
        };
        let running = self
            .engine()
            .map_or_else(Vec::new, |e| e.turns.live_in(project));
        for tab in running
            .iter()
            .filter(|t| !t.ended())
            .map(|t| &t.session)
            .chain(starting)
            .filter(|tab| !self.is_supervisor_session(tab))
        {
            room.put(tab, self.kind_of(project, tab).as_deref());
        }
        room
    }

    /// Why no new tab of this kind may start now. The tabs that wait for a
    /// place are before it.
    pub(crate) fn place_refusal(&self, project: &str, kind: Option<&str>) -> Option<String> {
        let limits = self.limits_of(project);
        if limits == Limits::default() {
            return None;
        }
        let (starting, waiting) = self.followups.wakeups.places(project);
        let mut room = self.room(project, &limits, &starting);
        for (tab, _) in waiting {
            let _ = room.take(&tab, self.kind_of(project, &tab).as_deref());
        }
        room.take("", kind).err()
    }

    /// The tabs that work, or are about to.
    pub(crate) fn working_count(&self, project: &str) -> u64 {
        let (starting, waiting) = self.followups.wakeups.places(project);
        let none = Limits::default();
        let mut room = self.room(project, &none, &starting);
        for (tab, _) in &waiting {
            room.put(tab, None);
        }
        room.tabs.len() as u64
    }

    /// The actions `working` and `kind-limit`: `name` is the kind, `limit`
    /// null for none.
    pub(crate) fn set_place_limit(
        &self,
        project: &str,
        name: Option<&str>,
        limit: Option<&Value>,
        hand: Hand,
        right: &Right,
    ) -> Result<(), (u16, String)> {
        let limit = match limit {
            Some(Value::Null) => None,
            Some(v) if v.as_u64().is_some_and(|n| n <= MAX_QUEUE_CAP) => v.as_u64(),
            _ => {
                return Err((
                    400,
                    format!("limit is a whole number from 0 to {MAX_QUEUE_CAP}, or null for none"),
                ));
            }
        };
        if name.is_some_and(|n| !entry_id(n)) {
            return Err((
                400,
                "kind is 1–40 characters of letters, digits, \".\", \"_\" or \"-\"".into(),
            ));
        }
        let held = lock(&self.queue_file);
        let dir = self.ensure_dir(project).map_err(|why| (500, why))?;
        let known = self.limits_of(project);
        let kept = fsx::read_to_change(&dir.join(FILE), |v| read(v).is_some());
        let kept = kept.map_err(|why| (500, why))?;
        let mut limits = kept.as_ref().and_then(read).unwrap_or(known);
        let before = match name {
            Some(name) => limits.kinds.get(name).copied(),
            None => limits.working,
        };
        let widens = before.is_some_and(|before| limit.is_none_or(|now| now > before));
        right
            .check(hand, widens)
            .map_err(|why| (403, why.to_string()))?;
        match (name, limit) {
            (None, _) => limits.working = limit,
            (Some(name), Some(n)) => {
                limits.kinds.insert(name.into(), n);
            }
            (Some(name), None) => {
                limits.kinds.remove(name);
            }
        }
        if limits.kinds.len() > MAX_KINDS {
            return Err((400, format!("at most {MAX_KINDS} kinds have a limit")));
        }
        write_private(
            &dir.join(FILE),
            &json!({"version": 1, "working": limits.working, "kinds": limits.kinds}),
            Value::is_object,
        )
        .map_err(|why| (500, why))?;
        drop(held);
        let what = name.map_or_else(|| "working tabs".into(), |n| format!("kind \"{n}\""));
        let to = limit.map_or_else(|| "no limit".into(), |n| n.to_string());
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "place-limit", "by": hand.name(), "tab": null, "wakeId": null,
                "reason": format!("{}: {what}: {to}", hand.name())}),
        );
        // Kicks the opener as the cap does.
        self.announce(
            "supervisor.queue",
            json!({"projectId": project, "change": "cap"}),
        );
        self.followups.wakeups.place_freed(project);
        Ok(())
    }

    pub(crate) fn places_view(&self, project: &str) -> Value {
        let limits = self.limits_of(project);
        let (starting, waiting) = self.followups.wakeups.places(project);
        let room = self.room(project, &limits, &starting);
        let since: Vec<Value> = waiting
            .iter()
            .map(|(tab, at)| json!({"sessionId": tab, "since": js::iso(*at)}))
            .collect();
        let waiting: Vec<&String> = waiting.iter().map(|(tab, _)| tab).collect();
        json!({"limit": limits.working, "kinds": limits.kinds,
            "working": room.tabs.len(), "waiting": waiting, "waitingSince": since})
    }
}
