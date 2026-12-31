//! What starts a named command without anybody (ADR-0152 rule 7): a time,
//! or an event this engine saw. Text is never one.
//!
//! Everything is derived from records: a start that is due is written down
//! first, under an id made of what it is due for, and then started or noted as
//! missed. So a restart finds the ones that still wait, and nothing twice.

use std::collections::HashSet;
use std::sync::Arc;

use marvin_base::json::truthy;
use marvin_base::tz::{self, Zone};
use marvin_base::{fsx, js};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::command_runs::{By, Refused};
use crate::commands::{Command, is_name};
use crate::inbox::Draft;
use crate::util::{lock, read_lines, str_of, warn};

/// How late a start may be without counting as late.
pub const GRACE_MS: i64 = 5 * 60_000;
pub const MIN_EVERY: u64 = 5;
const MAX_EVERY: u64 = 7 * 24 * 60;
/// Commands one after the other, each started by the end of the one before.
pub const MAX_CHAIN: u64 = 5;
/// An older event is history, not a reason to start something.
const EVENT_MS: i64 = 24 * 60 * 60_000;
const COMMANDS_LOCK: &str = "commands.lock";
const DAY_MS: i64 = 86_400_000;
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// A time of the user's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    /// Minutes from one start to the next.
    Every(u64),
    /// By the Mac's clock, on these days (1 is Monday).
    At { minute: i64, days: Vec<u8> },
}

/// Something the engine sees in its own records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum On {
    Merged,
    MergeFailed,
    TabClosed,
    /// Another command ended: its name, and whether it did well.
    Ended(String, bool),
}

/// One start that is due.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Occurrence {
    /// Tells it apart from every other one of the same time.
    pub(crate) mark: String,
    at: i64,
    /// Earlier ones that nobody handled.
    skipped: i64,
}

impl When {
    pub fn read(v: &Value) -> Result<Self, String> {
        const HOW: &str = "a time is {every: minutes} or {at: \"HH:MM\", days: [1 to 7]}";
        if !v["every"].is_null() {
            let n = v["every"].as_u64();
            let n = n.filter(|n| (MIN_EVERY..=MAX_EVERY).contains(n));
            let n = n.ok_or_else(|| format!("every must be {MIN_EVERY} to {MAX_EVERY} minutes"))?;
            return Ok(Self::Every(n));
        }
        let text = v["at"].as_str().filter(|t| t.len() == 5).ok_or(HOW)?;
        let (h, m) = text.split_once(':').ok_or(HOW)?;
        let part = |t: &str, below: i64| {
            let digits = t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit());
            t.parse::<i64>().ok().filter(|n| digits && *n < below)
        };
        let minute = part(h, 24).ok_or(HOW)? * 60 + part(m, 60).ok_or(HOW)?;
        let mut days: Vec<u8> = match &v["days"] {
            Value::Null => (1..=7).collect(),
            Value::Array(days) => days
                .iter()
                .map(|d| {
                    u8::try_from(d.as_u64()?)
                        .ok()
                        .filter(|d| (1..=7).contains(d))
                })
                .collect::<Option<_>>()
                .ok_or(HOW)?,
            _ => return Err(HOW.into()),
        };
        days.sort_unstable();
        days.dedup();
        if days.is_empty() {
            return Err(HOW.into());
        }
        Ok(Self::At { minute, days })
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Every(n) => json!({"every": n}),
            Self::At { days, .. } => json!({"at": self.clock(), "days": days}),
        }
    }

    fn clock(&self) -> String {
        match self {
            Self::At { minute, .. } => format!("{:02}:{:02}", minute / 60, minute % 60),
            Self::Every(_) => String::new(),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Every(n) => format!("every {n} minutes"),
            Self::At { days, .. } if days.len() == 7 => format!("every day at {}", self.clock()),
            Self::At { days, .. } => {
                let names: Vec<&str> = days
                    .iter()
                    .filter_map(|d| DAYS.get(usize::from(*d) - 1).copied())
                    .collect();
                format!("at {} on {}", self.clock(), names.join(", "))
            }
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Every(n) => format!("every:{n}"),
            Self::At { days, .. } => {
                let days: String = days.iter().map(u8::to_string).collect();
                format!("at:{}:{days}", self.clock())
            }
        }
    }

    /// The newest start since the one handled last, or since it was given.
    /// `handled` is its mark. `Err` when the clock went back so far that the
    /// old mark says nothing any more: the mark to go on from.
    pub(crate) fn due(
        &self,
        handled: Option<&str>,
        given: i64,
        now: i64,
        zone: &Zone,
    ) -> Result<Option<Occurrence>, String> {
        match self {
            Self::Every(n) => {
                let step = i64::try_from(*n).unwrap_or(i64::MAX / 60_000) * 60_000;
                let last = handled.and_then(js::date_parse).unwrap_or(given);
                if last > now + GRACE_MS {
                    return Err(js::iso(now));
                }
                let steps = (now - last) / step;
                Ok((steps > 0).then(|| Occurrence {
                    mark: js::iso(last + steps * step),
                    at: last + steps * step,
                    skipped: steps - 1,
                }))
            }
            // By the date on the clock, so an hour that comes twice, or a
            // clock set back a little, starts it once.
            Self::At { minute, days } => {
                let today = zone.local_of(now).div_euclid(DAY_MS);
                let date = |day: i64| js::iso(day * DAY_MS).get(..10).unwrap_or("").to_string();
                let last = handled
                    .and_then(js::date_parse)
                    .map(|ms| ms.div_euclid(DAY_MS));
                if last.is_some_and(|last| last > today + 1) {
                    return Err(date(today));
                }
                // 1970-01-01 was a Thursday.
                let on = |day: i64| {
                    let weekday = (day + 3).rem_euclid(7) + 1;
                    days.iter().any(|d| i64::from(*d) == weekday)
                };
                let at = |day: i64| zone.utc_of(day * DAY_MS + minute * 60_000);
                let first = zone.local_of(given).div_euclid(DAY_MS);
                let from = last.map_or(first, |last| last + 1).max(today - 366);
                let open: Vec<i64> = (from..=today)
                    .filter(|day| on(*day) && at(*day) <= now && at(*day) > given)
                    .collect();
                Ok(open.last().map(|day| Occurrence {
                    mark: date(*day),
                    at: at(*day),
                    skipped: open.len() as i64 - 1,
                }))
            }
        }
    }
}

impl On {
    pub fn read(v: &Value) -> Result<Self, String> {
        let named = |name: &str, ok| is_name(name).then(|| Self::Ended(name.into(), ok));
        let text = v.as_str().unwrap_or("");
        match text {
            "branch-merged" => Some(Self::Merged),
            "merge-failed" => Some(Self::MergeFailed),
            "tab-closed" => Some(Self::TabClosed),
            _ => match text.split_once(':') {
                Some(("succeeded", name)) => named(name, true),
                Some(("failed", name)) => named(name, false),
                _ => None,
            },
        }
        .ok_or_else(|| {
            "an event is branch-merged, merge-failed, tab-closed, succeeded:<command> or failed:<command>"
                .into()
        })
    }

    pub fn to_text(&self) -> String {
        match self {
            Self::Merged => "branch-merged".into(),
            Self::MergeFailed => "merge-failed".into(),
            Self::TabClosed => "tab-closed".into(),
            Self::Ended(name, true) => format!("succeeded:{name}"),
            Self::Ended(name, false) => format!("failed:{name}"),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Merged => "when MARVIN's merge pass has merged a branch".into(),
            Self::MergeFailed => "when a merge of the merge pass, or its gate, has failed".into(),
            Self::TabClosed => "when a tab is closed".into(),
            Self::Ended(name, true) => format!("when the command \"{name}\" has ended well"),
            Self::Ended(name, false) => format!("when the command \"{name}\" has failed"),
        }
    }
}

/// What a project's record of runs says about the starts.
struct Told {
    lines: Vec<Value>,
    ids: HashSet<String>,
}

impl Told {
    fn of(&self, what: &str) -> impl DoubleEndedIterator<Item = &Value> {
        self.lines.iter().filter(move |l| l["what"] == what)
    }

    /// Written down, and neither started nor given up.
    fn open(&self) -> Vec<Value> {
        let over: HashSet<&str> = self
            .lines
            .iter()
            .filter(|l| l["what"] == "started" || l["what"] == "missed")
            .map(|l| str_of(l, "due"))
            .collect();
        self.of("due")
            .filter(|l| !over.contains(str_of(l, "due")))
            .cloned()
            .collect()
    }

    fn handled(&self, command: &str, key: &str) -> Option<&str> {
        self.lines
            .iter()
            .rev()
            .find(|l| l["commandId"] == command && l["key"] == key)
            .and_then(|l| l["mark"].as_str())
    }
}

/// Reasons that pass by themselves.
fn passes(code: &str, by: By) -> bool {
    matches!(code, "busy" | "machine" | "engine") || (code == "running" && by == By::Event)
}

impl Supervisor {
    fn told_starts(&self, project: &str) -> Told {
        let lines = self.runs_file(project).map(|f| read_lines(&f));
        let lines = lines.unwrap_or_default();
        let ids = lines
            .iter()
            .filter_map(|l| l["due"].as_str().map(str::to_string))
            .collect();
        Told { lines, ids }
    }

    /// Newest first: the starts that did not happen, and why.
    pub(crate) fn missed_starts(&self, project: &str) -> Vec<Value> {
        let told = self.told_starts(project);
        told.of("missed").rev().take(50).cloned().collect()
    }

    pub(crate) fn waiting_starts(&self, project: &str) -> Vec<Value> {
        let why = lock(&self.waiting_commands);
        self.told_starts(project)
            .open()
            .into_iter()
            .map(|mut l| {
                l["why"] = why.get(str_of(&l, "due")).cloned().into();
                l
            })
            .collect()
    }

    /// The projects with a command that something may start.
    pub(crate) fn projects_with_starts(&self) -> Vec<String> {
        let names = fsx::read_dir_names(&self.data.0.join("supervisor")).unwrap_or_default();
        let on = |c: &Command| !(c.terms.times.is_empty() && c.terms.events.is_empty());
        names
            .into_iter()
            .filter(|p| {
                self.dir(p)
                    .is_some_and(|d| d.join("commands.json").is_file())
            })
            .filter(|p| self.commands(p).iter().any(|(c, _)| on(c)))
            .collect()
    }

    /// Writes down what is due, and starts what can start. `tabs` also looks
    /// for tabs that were closed, which reads every tab's record.
    pub fn start_due_commands(self: &Arc<Self>, project: &str, tabs: bool) {
        let _one = lock(&self.starting);
        let all: Vec<Command> = self
            .commands(project)
            .into_iter()
            .filter_map(|(c, refused)| refused.is_none().then_some(c))
            .collect();
        let told = self.told_starts(project);
        if all.is_empty() && told.open().is_empty() {
            return;
        }
        // Another engine with the same data starts them.
        if !self.acquire_lock(project, COMMANDS_LOCK) {
            return;
        }
        let mut waiting = told.open();
        for due in self.new_starts(project, &all, &told, tabs) {
            if let Err(why) = self.note_run(project, due.clone()) {
                warn(&format!("[supervisor] a start was not written down: {why}"));
                continue;
            }
            if due["what"] == "due" {
                waiting.push(due);
            }
        }
        let mut before: HashSet<String> = HashSet::new();
        for due in &waiting {
            self.start_due(project, &all, due, &mut before);
        }
        self.shorten_runs(project);
    }

    fn new_starts(&self, project: &str, all: &[Command], told: &Told, tabs: bool) -> Vec<Value> {
        let now = self.now_ms();
        let zone = tz::here();
        let mut out = Vec::new();
        for c in all {
            let given = js::date_parse(&c.created_at).unwrap_or(i64::MAX);
            let line = |what: &str| json!({"what": what, "commandId": c.id, "name": c.terms.name, "chain": 0});
            for when in &c.terms.times {
                let key = when.key();
                match when.due(told.handled(&c.id, &key), given, now, &zone) {
                    Ok(None) => {}
                    Ok(Some(o)) => {
                        let mut l = line("due");
                        l["due"] = format!("{}:{key}:{}", c.id, o.mark).into();
                        l["by"] = "time".into();
                        l["cause"] = when.describe().into();
                        l["dueAt"] = js::iso(o.at).into();
                        l["skipped"] = o.skipped.into();
                        l["key"] = key.into();
                        l["mark"] = o.mark.into();
                        out.push(l);
                    }
                    Err(mark) => {
                        let mut l = line("clock");
                        l["key"] = key.into();
                        l["mark"] = mark.into();
                        out.push(l);
                    }
                }
            }
            let since = given.max(now - EVENT_MS);
            for on in &c.terms.events {
                for (id, at, chain, cause) in self.happened(project, on, told, tabs) {
                    if js::date_parse(&at).is_none_or(|at| at < since) {
                        continue;
                    }
                    let mut l = line("due");
                    l["due"] = format!("{}:{}:{id}", c.id, on.to_text()).into();
                    l["by"] = "event".into();
                    l["cause"] = cause.into();
                    l["dueAt"] = at.into();
                    l["chain"] = chain.into();
                    out.push(l);
                }
            }
        }
        out.retain(|l| l["what"] != "due" || !told.ids.contains(str_of(l, "due")));
        out
    }

    /// What happened of one kind: an id, when, how long the chain is by now,
    /// and what to tell the user.
    fn happened(
        &self,
        project: &str,
        on: &On,
        told: &Told,
        tabs: bool,
    ) -> Vec<(String, String, u64, String)> {
        let branch = |b: &Value, how: &str| {
            let (name, at) = (str_of(b, "branch"), str_of(b, "at"));
            (
                format!("{name}@{at}"),
                at.to_string(),
                0,
                format!("{how} {name}"),
            )
        };
        match on {
            On::Merged => self.read_merge(project)["branches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["status"] == "merged")
                .map(|b| branch(b, "merged"))
                .collect(),
            On::MergeFailed => self
                .failed_merges(project)
                .iter()
                .map(|b| branch(b, "not merged:"))
                .collect(),
            On::TabClosed if tabs => marvin_sessions::meta::list_session_metas(&self.data, project)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|m| {
                    let id = m.get("marvinSessionId")?.as_str()?.to_string();
                    let at = m.get("closedAt").filter(|v| truthy(Some(v)))?;
                    let at = at.as_str()?.to_string();
                    let own = self.is_supervisor_session(&id);
                    (!own).then(|| (format!("{id}@{at}"), at, 0, format!("tab {id} closed")))
                })
                .collect(),
            On::TabClosed => Vec::new(),
            On::Ended(name, well) => {
                let began = |run: &str| {
                    told.of("started")
                        .find(|l| l["run"] == run && l["name"] == name.as_str())
                };
                told.of("ended")
                    .filter(|l| l["ok"] == *well)
                    // One that was ended on purpose, or cut off, is neither.
                    .filter(|l| l["state"] == "ended" || l["state"] == "time-limit")
                    .filter_map(|l| {
                        let run = str_of(l, "run");
                        let chain = began(run)?["chain"].as_u64().unwrap_or(0) + 1;
                        let how = if *well { "ended well" } else { "failed" };
                        Some((
                            run.to_string(),
                            str_of(l, "at").to_string(),
                            chain,
                            format!("\"{name}\" {how}"),
                        ))
                    })
                    .collect()
            }
        }
    }

    fn start_due(
        self: &Arc<Self>,
        project: &str,
        all: &[Command],
        due: &Value,
        before: &mut HashSet<String>,
    ) {
        let id = str_of(due, "due");
        let by = if due["by"] == "time" {
            By::Time
        } else {
            By::Event
        };
        let late = self.now_ms() - js::date_parse(str_of(due, "dueAt")).unwrap_or(0);
        let chain = due["chain"].as_u64().unwrap_or(0);
        let c = all.iter().find(|c| c.id == str_of(due, "commandId"));
        let tried: Result<String, Refused> = match c {
            None => Err(("withdrawn", "the command is no longer approved".into())),
            Some(_) if chain > MAX_CHAIN => Err((
                "chain",
                format!("{MAX_CHAIN} commands one after the other are the most"),
            )),
            // The one that waits runs after this event too, so it is enough.
            Some(c) if before.contains(&c.id) => Err((
                "waits",
                "an earlier start of it still waits, and counts for this one too".into(),
            )),
            Some(c) => match self.held_now(project) {
                Some(held) => Err(held),
                None if late > GRACE_MS && !c.terms.late_once => Err((
                    "late",
                    "it could not start in time, and is not to start late".into(),
                )),
                None => {
                    let mut told = json!({"due": id, "cause": due["cause"], "dueAt": due["dueAt"],
                        "chain": chain});
                    if late > GRACE_MS {
                        told["lateMs"] = late.into();
                    }
                    self.start_command(project, &c.terms.name, by, Some(&told))
                }
            },
        };
        match tried {
            Ok(_) => {
                lock(&self.waiting_commands).remove(id);
            }
            Err((code, why)) if passes(code, by) => {
                before.insert(str_of(due, "commandId").into());
                let new = lock(&self.waiting_commands).insert(id.into(), why.clone());
                if new.as_ref() != Some(&why) {
                    self.announce_start(project, due, "waiting");
                }
            }
            Err((code, why)) => {
                lock(&self.waiting_commands).remove(id);
                let mut line = due.clone();
                line["what"] = "missed".into();
                line["code"] = code.into();
                line["why"] = why.as_str().into();
                // The mark stays with the line that was due.
                if let Some(line) = line.as_object_mut() {
                    line.shift_remove("key");
                    line.shift_remove("mark");
                }
                if let Err(why) = self.note_run(project, line) {
                    warn(&format!("[supervisor] a missed start was not noted: {why}"));
                }
                self.announce_start(project, due, "missed");
                if matches!(code, "changed" | "ledger" | "not-approved" | "chain") {
                    self.say_not_started(project, due, &why);
                }
            }
        }
    }

    fn announce_start(&self, project: &str, due: &Value, change: &str) {
        self.announce(
            "supervisor.commands",
            json!({"projectId": project, "id": due["commandId"], "name": due["name"],
                "change": change}),
        );
    }

    /// Nobody is there to read the refusal, so it is a card, once per reason.
    fn say_not_started(&self, project: &str, due: &Value, why: &str) {
        let chain = due["chain"].as_u64() > Some(MAX_CHAIN);
        let because = json!({"code": "human-only", "label": "A command MARVIN runs is yours to approve", "rule": "ADR-0152"});
        let mut draft = Draft::new(None, "queue", because, "shadow");
        draft.queue = json!({"kind": "command-refused", "commandId": due["commandId"], "text": [
            format!("\"{}\" was due ({}) and did not start: {why}.",
                str_of(due, "name"), str_of(due, "cause")),
            if chain {
                "What follows it did not run either. You can start it yourself."
            } else {
                "Approve it again if it should run as it is now."
            },
        ]});
        draft.dedupe_key = Some(format!("command-due:{}:{why}", str_of(due, "commandId")));
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] card not saved: {why}"));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        js::date_parse(&format!("{text}:00Z")).unwrap()
    }

    fn when(v: Value) -> When {
        When::read(&v).unwrap()
    }

    fn zone() -> Zone {
        Zone::load(Some("Europe/Berlin"))
    }

    /// Follows a clock through these readings (UTC), as the engine does.
    fn follow(w: &When, given: &str, clock: &[&str]) -> Vec<(String, i64)> {
        let (mut handled, mut out) = (None::<String>, Vec::new());
        for now in clock {
            match w.due(handled.as_deref(), at(given), at(now), &zone()) {
                Ok(None) => {}
                Ok(Some(o)) => {
                    out.push((js::iso(o.at)[..16].to_string(), o.skipped));
                    handled = Some(o.mark);
                }
                Err(mark) => handled = Some(mark),
            }
        }
        out
    }

    #[test]
    fn only_what_can_be_read_whole_is_a_time() {
        for bad in [
            json!({}),
            json!("02:30"),
            json!({"every": 4}),
            json!({"every": 1.5}),
            json!({"every": "60"}),
            json!({"every": 100_000}),
            json!({"at": "2:30"}),
            json!({"at": "24:00"}),
            json!({"at": "02:60"}),
            json!({"at": "+2:30"}),
            json!({"at": "02:30", "days": []}),
            json!({"at": "02:30", "days": [0]}),
            json!({"at": "02:30", "days": [8]}),
            json!({"at": "02:30", "days": "1"}),
        ] {
            assert!(When::read(&bad).is_err(), "{bad}");
        }
        let one = when(json!({"at": "02:30", "days": [5, 1, 1]}));
        assert_eq!(one.to_json(), json!({"at": "02:30", "days": [1, 5]}));
        assert_eq!(one.describe(), "at 02:30 on Monday, Friday");
        for bad in ["", "merged", "succeeded:", "failed:Two Words", "text:x"] {
            assert!(On::read(&json!(bad)).is_err(), "{bad}");
        }
        for good in ["tab-closed", "succeeded:one", "failed:one"] {
            assert_eq!(On::read(&json!(good)).unwrap().to_text(), good);
        }
    }

    #[test]
    fn once_a_day_through_both_changes_of_the_clock() {
        let w = when(json!({"at": "02:30"}));
        // In spring 02:30 does not come: it starts at 03:30, the same instant
        // the clock would have shown.
        let clock = [
            "2026-03-28T01:29",
            "2026-03-28T01:31",
            "2026-03-29T01:29",
            "2026-03-29T01:31",
            "2026-03-29T02:31",
            "2026-03-30T00:31",
        ];
        let got = follow(&w, "2026-03-27T12:00", &clock);
        assert_eq!(
            got,
            [
                ("2026-03-28T01:30".into(), 0),
                ("2026-03-29T01:30".into(), 0),
                ("2026-03-30T00:30".into(), 0),
            ]
        );
        // In autumn it comes twice: the first counts.
        let clock = [
            "2026-10-25T00:31",
            "2026-10-25T01:29",
            "2026-10-25T01:31",
            "2026-10-26T01:31",
        ];
        let got = follow(&w, "2026-10-24T12:00", &clock);
        assert_eq!(
            got,
            [
                ("2026-10-25T00:30".into(), 0),
                ("2026-10-26T01:30".into(), 0),
            ]
        );
    }

    #[test]
    fn a_clock_that_goes_back_repeats_nothing() {
        let w = when(json!({"at": "02:30"}));
        // A little, and over midnight.
        let clock = [
            "2026-06-10T00:31",
            "2026-06-10T00:20",
            "2026-06-10T00:31",
            "2026-06-09T21:50",
            "2026-06-10T00:40",
            "2026-06-11T00:31",
        ];
        let got = follow(&w, "2026-06-09T12:00", &clock);
        assert_eq!(got.len(), 2, "{got:?}");
        // By days: today counts as done, and tomorrow is a day like any other.
        let clock = [
            "2026-06-20T00:31",
            "2026-06-10T00:10",
            "2026-06-10T00:31",
            "2026-06-11T00:31",
        ];
        let got = follow(&w, "2026-06-09T12:00", &clock);
        assert_eq!(got[1].0, "2026-06-11T00:30", "{got:?}");
        assert_eq!(got.len(), 2);

        let w = when(json!({"every": 30}));
        let clock = [
            "2026-06-10T10:30",
            "2026-06-10T08:00",
            "2026-06-10T08:29",
            "2026-06-10T08:31",
        ];
        let got = follow(&w, "2026-06-10T10:00", &clock);
        assert_eq!(
            got,
            [
                ("2026-06-10T10:30".into(), 0),
                ("2026-06-10T08:30".into(), 0),
            ]
        );
    }

    #[test]
    fn what_the_mac_slept_through_is_one_start() {
        let w = when(json!({"every": 30}));
        let got = follow(&w, "2026-06-10T10:00", &["2026-06-10T18:10"]);
        assert_eq!(got, [("2026-06-10T18:00".into(), 15)]);
        // Weekdays only, from a Friday to the Tuesday after.
        let w = when(json!({"at": "09:00", "days": [1, 2, 3, 4, 5]}));
        let clock = ["2026-06-12T07:01", "2026-06-14T12:00", "2026-06-16T12:00"];
        let got = follow(&w, "2026-06-12T06:00", &clock);
        assert_eq!(
            got,
            [
                ("2026-06-12T07:00".into(), 0),
                ("2026-06-16T07:00".into(), 1),
            ]
        );
        // Given after its hour, it starts tomorrow.
        assert!(follow(&w, "2026-06-12T08:00", &["2026-06-12T20:00"]).is_empty());
    }
}
