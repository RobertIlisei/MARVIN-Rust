//! What waits for the user is said again until it is settled (ADR-0152): a
//! card of the inbox, an open card of a tab, a question a tab ended with.
//!
//! It is an event on the project's feed and nothing else. No wake starts, and
//! saying it again settles nothing. The feed is open to more than the holder
//! of the token, so the event carries ids and times, never what a card says.

use std::collections::BTreeMap;
use std::path::PathBuf;

use marvin_base::{fsx, js, json, tz};
use marvin_sessions::meta;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::facts::age_text;
use crate::util::{lock, str_of, warn, write_private};

const MINUTE_MS: i64 = 60_000;
const DEFAULT_MINUTES: i64 = 60;
/// The longest silence between two reminders of one thing.
const MOST_MINUTES: i64 = 24 * 60;

/// The user's, one for all projects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminders {
    /// After how long the first one comes; `None` is never.
    pub after_minutes: Option<i64>,
    /// Minutes of the local day, from and to; it may pass midnight.
    pub quiet: Option<(i64, i64)>,
}

impl Default for Reminders {
    fn default() -> Self {
        Self {
            after_minutes: Some(DEFAULT_MINUTES),
            quiet: None,
        }
    }
}

fn minutes_of_day(v: &Value) -> Option<i64> {
    let (h, m) = v.as_str()?.split_once(':')?;
    let two = |t: &str, most: i64| {
        (t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse::<i64>().ok())
            .flatten()
            .filter(|n| *n < most)
    };
    Some(two(h, 24)? * 60 + two(m, 60)?)
}

impl Reminders {
    /// `afterMinutes` is a number, `null` for never, or left out for the default.
    pub fn read(v: &Value) -> Result<Self, String> {
        let all = v.as_object().ok_or("the reminders must be an object")?;
        let after_minutes = match all.get("afterMinutes") {
            None => Some(DEFAULT_MINUTES),
            Some(Value::Null) => None,
            Some(n) => Some(
                n.as_i64()
                    .filter(|n| (5..=MOST_MINUTES).contains(n))
                    .ok_or(format!("afterMinutes must be from 5 to {MOST_MINUTES}"))?,
            ),
        };
        let quiet = match &v["quiet"] {
            Value::Null => None,
            q => Some(
                minutes_of_day(&q["from"])
                    .zip(minutes_of_day(&q["to"]))
                    .filter(|(from, to)| from != to)
                    .ok_or("quiet must be {from: \"HH:MM\", to: \"HH:MM\"}")?,
            ),
        };
        Ok(Self {
            after_minutes,
            quiet,
        })
    }

    pub fn to_json(&self) -> Value {
        let clock = |m: i64| format!("{:02}:{:02}", m / 60, m % 60);
        json!({"afterMinutes": self.after_minutes,
            "quiet": self.quiet.map(|(from, to)| json!({"from": clock(from), "to": clock(to)}))})
    }

    fn is_quiet(&self, local_ms: i64) -> bool {
        let at = local_ms.div_euclid(MINUTE_MS).rem_euclid(MOST_MINUTES);
        self.quiet.is_some_and(|(from, to)| {
            if from < to {
                (from..to).contains(&at)
            } else {
                at >= from || at < to
            }
        })
    }

    /// How long after the last word the next one comes: twice as long each
    /// time, a day at most.
    fn gap_ms(&self, said: u32) -> Option<i64> {
        let first = self.after_minutes?;
        Some((first << said.min(10)).min(MOST_MINUTES) * MINUTE_MS)
    }
}

/// One thing that waits.
struct Open {
    id: String,
    kind: String,
    session: Value,
    since: i64,
}

impl Supervisor {
    fn reminders_path(&self) -> PathBuf {
        self.data.0.join("reminders.json")
    }

    /// A file that cannot be read gives the default: silence would hide it.
    pub fn reminders(&self) -> Reminders {
        let text = fsx::read_text(&self.reminders_path()).unwrap_or_default();
        json::parse(&text)
            .and_then(|v| Reminders::read(&v).ok())
            .unwrap_or_default()
    }

    pub fn set_reminders(&self, to: &Reminders) -> Result<(), String> {
        let kept = fsx::keep_unreadable(&self.reminders_path(), Value::is_object);
        kept.map_err(|why| format!("the reminders were not saved: {why}"))?;
        fsx::write_atomic(
            &self.reminders_path(),
            format!("{}\n", json::stringify_pretty(&to.to_json())),
        )
        .map_err(|why| format!("the reminders were not saved: {why}"))
    }

    fn open_for_the_user(&self, project: &str) -> Vec<Open> {
        let metas = meta::list_session_metas(&self.data, project).unwrap_or_default();
        let mut out = Vec::new();
        let mut linked = Vec::new();
        for item in self.open_inbox(project) {
            linked.push(str_of(&item["linkedConfirm"], "toolUseId").to_string());
            out.push(Open {
                id: str_of(&item, "id").into(),
                kind: str_of(&item, "kind").into(),
                session: item["sessionId"].clone(),
                since: js::date_parse(str_of(&item, "createdAt")).unwrap_or_default(),
            });
        }
        if let Some(engine) = self.engine() {
            for turn in engine.turns.live_in(project) {
                for card in engine.confirms.open(&turn.turn) {
                    if linked.contains(&card.tool_use) {
                        continue;
                    }
                    out.push(Open {
                        id: card.tool_use,
                        kind: "card".into(),
                        session: turn.session.as_str().into(),
                        since: card.since_ms,
                    });
                }
            }
        }
        for m in &metas {
            let Some(raised) = m.get("attention").filter(|a| a.is_object()) else {
                continue;
            };
            if json::truthy(m.get("closedAt")) {
                continue;
            }
            let session = m
                .get("marvinSessionId")
                .and_then(Value::as_str)
                .unwrap_or("");
            out.push(Open {
                id: format!("{session}:{}", str_of(raised, "turnId")),
                kind: "question".into(),
                session: session.into(),
                since: js::date_parse(str_of(raised, "since")).unwrap_or_default(),
            });
        }
        out
    }

    /// Says again what is due, in one text. How often a thing was said is
    /// written down first, so a restart does not start from the beginning.
    pub fn remind(&self, project: &str) {
        let reminders = self.reminders();
        let now = self.now_ms();
        if reminders.after_minutes.is_none() || reminders.is_quiet(tz::here().local_of(now)) {
            return;
        }
        let Some(dir) = self.dir(project) else { return };
        let _one = lock(&self.reminding);
        let path = dir.join("reminders.json");
        // How often each was said. A count that cannot be read is moved aside
        // and begun again: without one nothing would be said any more.
        let before = match fsx::read_to_change(&path, Value::is_object) {
            Ok(before) => before.unwrap_or_default(),
            Err(why) => {
                warn(&format!("[supervisor] {why}"));
                if fsx::set_aside(&path).is_err() {
                    return;
                }
                Value::Null
            }
        };
        let mut after = BTreeMap::new();
        let mut due = Vec::new();
        for open in self.open_for_the_user(project) {
            let said = &before[&open.id];
            let times = u32::try_from(said["times"].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
            // A clock that went back does not make it wait for longer.
            let last = said["last"].as_i64().unwrap_or(open.since).min(now);
            let gap = reminders.gap_ms(times).unwrap_or(i64::MAX);
            if now - last >= gap {
                let times = times.saturating_add(1);
                after.insert(open.id.clone(), json!({"times": times, "last": now}));
                due.push((open, times));
            } else {
                after.insert(open.id, json!({"times": times, "last": last}));
            }
        }
        let after = json!(after);
        if after != before
            && (!due.is_empty() || !before.is_null())
            && let Err(why) = write_private(&path, &after, Value::is_object)
        {
            warn(&format!("[supervisor] reminders not saved: {why}"));
            return;
        }
        if due.is_empty() {
            return;
        }
        due.sort_by_key(|(open, _)| open.since);
        let oldest = age_text(now - due[0].0.since);
        let text = match due.len() {
            1 => format!("Something has waited for you for {oldest}."),
            n => format!("{n} things wait for you, the oldest for {oldest}."),
        };
        let items: Vec<Value> = due
            .iter()
            .map(|(o, times)| {
                json!({"id": o.id, "kind": o.kind, "sessionId": o.session,
                    "since": js::iso(o.since), "times": times})
            })
            .collect();
        self.announce(
            "supervisor.reminder",
            json!({"projectId": project, "text": text, "items": items}),
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_less_often_each_time_and_at_least_once_a_day() {
        let r = Reminders::default();
        let gaps: Vec<i64> = (0..8)
            .map(|n| r.gap_ms(n).unwrap() / MINUTE_MS / 60)
            .collect();
        assert_eq!(gaps, [1, 2, 4, 8, 16, 24, 24, 24]);
        assert_eq!(r.gap_ms(u32::MAX), Some(MOST_MINUTES * MINUTE_MS));
    }

    #[test]
    fn quiet_hours_may_pass_midnight() {
        let r = Reminders::read(&json!({"quiet": {"from": "22:00", "to": "07:30"}})).unwrap();
        let at = |h: i64, m: i64| r.is_quiet((h * 60 + m) * MINUTE_MS);
        assert!(at(22, 0) && at(3, 0) && at(7, 29));
        assert!(!at(7, 30) && !at(21, 59));
        assert_eq!(Reminders::read(&r.to_json()).unwrap(), r);
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        for bad in [
            json!([]),
            json!({"afterMinutes": 1}),
            json!({"afterMinutes": "60"}),
            json!({"quiet": {"from": "22:00"}}),
            json!({"quiet": {"from": "8:00", "to": "09:00"}}),
            json!({"quiet": {"from": "08:00", "to": "08:00"}}),
        ] {
            assert!(Reminders::read(&bad).is_err(), "{bad}");
        }
        let never = Reminders::read(&json!({"afterMinutes": null})).unwrap();
        assert_eq!(never.after_minutes, None);
    }
}
