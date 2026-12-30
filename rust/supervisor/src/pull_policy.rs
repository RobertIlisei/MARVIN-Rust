//! The user's policy for the backlog pull (ADR-0139 §3): one file in the
//! supervisor's own folder, read with a closed schema. A key or a value this
//! does not know refuses the whole file, and then nothing is pulled.

use std::collections::BTreeMap;

use marvin_base::{js, json};
use marvin_sessions::posture::{self, Patch};
use serde_json::{Map, Value};

use crate::queue::{MAX_QUEUE_CAP, entry_id};
use crate::util::digest;

pub const FILE: &str = "pull-policy.json";
const MAX_BYTES: usize = 64 * 1024;
const MAX_NAMES: usize = 100;
const MAX_NAME_CHARS: usize = 80;
/// More than this in a day is no cap.
const MAX_PER_DAY: u64 = 200;
const DAY_MINUTES: u32 = 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Priority,
    Release,
    Age,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Host {
    /// The one-minute load average.
    pub max_load: Option<f64>,
    pub min_free_memory_pct: Option<f64>,
    pub max_swap_mb: Option<f64>,
    /// Only ever more than the disk floor of a worktree, never less.
    pub min_free_disk_gb: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PullPolicy {
    pub enabled: bool,
    /// False: pulls are proposed and written down, not done.
    pub on: bool,
    pub order: Vec<Order>,
    pub release_order: Vec<String>,
    pub frozen: Vec<String>,
    /// The branch that shows that a release line is open.
    pub release_branches: BTreeMap<String, String>,
    /// Items with one of these wait while a release line is open.
    pub hold_tags: Vec<String>,
    pub exclude_tags: Vec<String>,
    pub allow_boundary_paths: bool,
    /// How many tabs may use a named resource at once.
    pub needs: BTreeMap<String, u64>,
    pub live_tabs: Option<u64>,
    pub working_tabs: Option<u64>,
    pub per_day: u64,
    pub host: Host,
    /// Minutes of the local day, from and to; empty is always.
    pub hours: Vec<(u32, u32)>,
    pub posture: Patch,
    pub delegation: String,
    pub ready_by: Vec<String>,
    /// Of the file's text; every ledger line of a pull carries it.
    pub digest: String,
}

impl PullPolicy {
    pub fn may_mark(&self, who: &str) -> bool {
        self.ready_by.iter().any(|w| w == who)
    }

    /// How long until the hours open, 0 inside them.
    pub fn minutes_until_open(&self, minute: u32) -> u32 {
        self.hours
            .iter()
            .map(|(from, to)| {
                let inside = if from < to {
                    (*from..*to).contains(&minute)
                } else {
                    minute >= *from || minute < *to
                };
                if inside {
                    0
                } else {
                    (from + DAY_MINUTES - minute) % DAY_MINUTES
                }
            })
            .min()
            .unwrap_or(0)
    }
}

type Read<T> = Result<T, String>;

/// An object whose every key is one of `keys`.
fn object<'a>(v: &'a Value, at: &str, keys: &[&str]) -> Read<&'a Map<String, Value>> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{at} must be an object"))?;
    match map.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(key) => Err(format!("{at} has an unknown key \"{key}\"")),
        None => Ok(map),
    }
}

fn flag(map: &Map<String, Value>, key: &str) -> Read<bool> {
    match map.get(key) {
        None => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("{key} must be true or false")),
    }
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && js::trim(text) == text
        && js::len(text) <= MAX_NAME_CHARS
        && !text.chars().any(char::is_control)
}

fn names(map: &Map<String, Value>, key: &str) -> Read<Vec<String>> {
    let Some(v) = map.get(key) else {
        return Ok(Vec::new());
    };
    v.as_array()
        .filter(|all| all.len() <= MAX_NAMES)
        .and_then(|all| {
            all.iter()
                .map(|n| n.as_str().filter(|n| is_name(n)).map(str::to_string))
                .collect()
        })
        .ok_or_else(|| format!("{key} must be a list of at most {MAX_NAMES} short names"))
}

fn whole(map: &Map<String, Value>, key: &str, least: u64, most: u64) -> Read<Option<u64>> {
    match map.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| (least..=most).contains(n))
            .map(Some)
            .ok_or_else(|| format!("{key} must be a whole number from {least} to {most}")),
    }
}

fn amount(map: &Map<String, Value>, key: &str, most: f64) -> Read<Option<f64>> {
    match map.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| (0.0..=most).contains(n))
            .map(Some)
            .ok_or_else(|| format!("{key} must be a number from 0 to {most}")),
    }
}

/// A branch name that git reads as nothing else.
fn is_branch(name: &str) -> bool {
    is_name(name)
        && !name.starts_with(['-', '/', '.'])
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-+".contains(&b))
}

fn clock(v: &Value, key: &str) -> Option<u32> {
    let (h, m) = v[key].as_str()?.split_once(':')?;
    let two = |t: &str, most: u32| {
        (t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse::<u32>().ok())
            .flatten()
            .filter(|n| *n < most)
    };
    Some(two(h, 24)? * 60 + two(m, 60)?)
}

const KEYS: &[&str] = &[
    "enabled",
    "stage",
    "order",
    "releases",
    "excludeTags",
    "allowBoundaryPaths",
    "needs",
    "caps",
    "host",
    "hours",
    "posture",
    "delegation",
    "readyBy",
];
const DELEGATIONS: [&str; 4] = ["off", "observe", "answer-questions", "answer-confirms"];

/// The policy a file holds, or the one reason it holds none.
pub fn read(text: &str) -> Read<PullPolicy> {
    if text.len() > MAX_BYTES {
        return Err("the file is too large".into());
    }
    let raw = json::parse(text).ok_or("the file is not JSON")?;
    let all = object(&raw, "the policy", KEYS)?;
    let empty = Value::Object(Map::new());
    let part = |key: &str| all.get(key).unwrap_or(&empty);

    let order = match all.get("order") {
        None => vec![Order::Priority, Order::Release, Order::Age],
        Some(v) => {
            let mut order = Vec::new();
            for name in v.as_array().into_iter().flatten() {
                let one = match name.as_str() {
                    Some("priority") => Order::Priority,
                    Some("release") => Order::Release,
                    Some("age") => Order::Age,
                    _ => return Err("order names priority, release and age".into()),
                };
                if order.contains(&one) {
                    return Err("order names one of them twice".into());
                }
                order.push(one);
            }
            if order.is_empty() {
                return Err("order must be a list of priority, release and age".into());
            }
            order
        }
    };
    let releases = object(
        part("releases"),
        "releases",
        &["order", "frozen", "branches", "holdTags"],
    )?;
    let mut release_branches = BTreeMap::new();
    if let Some(v) = releases.get("branches") {
        for (release, branch) in v.as_object().ok_or("branches must be an object")? {
            let branch = branch
                .as_str()
                .filter(|b| is_branch(b) && is_name(release))
                .ok_or_else(|| format!("branches: \"{release}\" needs the name of a branch"))?;
            release_branches.insert(release.clone(), branch.to_string());
        }
    }
    let mut needs = BTreeMap::new();
    if let Some(v) = all.get("needs") {
        for (name, most) in v.as_object().ok_or("needs must be an object")? {
            let most = most
                .as_u64()
                .filter(|n| *n <= MAX_QUEUE_CAP && entry_id(name))
                .ok_or_else(|| {
                    format!("needs: \"{name}\" needs a whole number from 0 to {MAX_QUEUE_CAP}")
                })?;
            needs.insert(name.clone(), most);
        }
    }
    let caps = object(part("caps"), "caps", &["liveTabs", "workingTabs", "perDay"])?;
    let host = object(
        part("host"),
        "host",
        &["maxLoad", "minFreeMemoryPct", "maxSwapMb", "minFreeDiskGb"],
    )?;
    let hours = match all.get("hours") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 10)
            .and_then(|a| {
                a.iter()
                    .map(|h| {
                        let (from, to) = (clock(h, "from")?, clock(h, "to")?);
                        (from != to && h.as_object()?.len() == 2).then_some((from, to))
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or("hours must be a list of {from: \"HH:MM\", to: \"HH:MM\"}")?,
    };
    let posture = match all.get("posture") {
        None => Patch::default(),
        Some(v) => posture::validate_posture_patch(v)?,
    };
    let delegation = match all.get("delegation") {
        // Less than ADR-0139 allows without a word: the default watches only.
        None => "observe",
        Some(v) => v
            .as_str()
            .filter(|d| DELEGATIONS.contains(d))
            .ok_or_else(|| format!("delegation must be one of {}", DELEGATIONS.join(", ")))?,
    };
    let ready_by = match all.get("readyBy") {
        None => vec!["owner".to_string(), "supervisor".to_string()],
        Some(_) => {
            let who = names(all, "readyBy")?;
            if who.iter().any(|w| w != "owner" && w != "supervisor") {
                return Err("readyBy names owner and supervisor only".into());
            }
            who
        }
    };
    let enabled = flag(all, "enabled")?;
    let per_day = whole(caps, "perDay", 0, MAX_PER_DAY)?;
    if enabled && per_day.is_none() {
        return Err("an enabled policy names caps.perDay".into());
    }
    if enabled && posture.permission_strategy.is_none() {
        return Err("an enabled policy names posture.permissionStrategy".into());
    }
    Ok(PullPolicy {
        enabled,
        on: match all.get("stage").map(Value::as_str) {
            None | Some(Some("shadow")) => false,
            Some(Some("on")) => true,
            Some(_) => return Err("stage must be shadow or on".into()),
        },
        order,
        release_order: names(releases, "order")?,
        frozen: names(releases, "frozen")?,
        release_branches,
        hold_tags: names(releases, "holdTags")?,
        exclude_tags: names(all, "excludeTags")?,
        allow_boundary_paths: flag(all, "allowBoundaryPaths")?,
        needs,
        live_tabs: whole(caps, "liveTabs", 0, MAX_QUEUE_CAP)?,
        working_tabs: whole(caps, "workingTabs", 0, MAX_QUEUE_CAP)?,
        per_day: per_day.unwrap_or(0),
        host: Host {
            max_load: amount(host, "maxLoad", 10_000.0)?,
            min_free_memory_pct: amount(host, "minFreeMemoryPct", 100.0)?,
            max_swap_mb: amount(host, "maxSwapMb", 1e9)?,
            min_free_disk_gb: amount(host, "minFreeDiskGb", 1e6)?,
        },
        hours,
        posture,
        delegation: delegation.into(),
        ready_by,
        digest: digest(text),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAST: &str =
        r#"{"enabled": true, "caps": {"perDay": 3}, "posture": {"permissionStrategy": "gated"}}"#;

    #[test]
    fn what_is_not_said_is_the_careful_value() {
        let p = read(LEAST).expect("a policy");
        assert!(p.enabled && !p.on && !p.allow_boundary_paths);
        assert_eq!((p.per_day, p.delegation.as_str()), (3, "observe"));
        assert_eq!(p.order, [Order::Priority, Order::Release, Order::Age]);
        assert_eq!(p.ready_by, ["owner", "supervisor"]);
        assert!(!read("{}").expect("a policy").enabled);
    }

    #[test]
    fn one_wrong_key_or_value_refuses_the_whole_file() {
        for bad in [
            "",
            "[]",
            r#"{"enabled": "yes"}"#,
            r#"{"enabeld": true}"#,
            r#"{"enabled": true}"#,
            r#"{"enabled": true, "caps": {"perDay": 3}}"#,
            r#"{"enabled": true, "posture": {"permissionStrategy": "gated"}}"#,
            r#"{"stage": "live"}"#,
            r#"{"order": ["priority", "priority"]}"#,
            r#"{"order": ["mood"]}"#,
            r#"{"order": []}"#,
            r#"{"releases": {"brances": {}}}"#,
            r#"{"releases": {"branches": {"2.0": "--exec=x"}}}"#,
            r#"{"releases": {"frozen": "2.0"}}"#,
            r#"{"caps": {"perDay": 0.5}}"#,
            r#"{"caps": {"perDay": 5000}}"#,
            r#"{"caps": {"liveTabs": -1}}"#,
            r#"{"host": {"maxLoad": "8"}}"#,
            r#"{"host": {"minFreeMemoryPct": 101}}"#,
            r#"{"hours": [{"from": "24:00", "to": "06:00"}]}"#,
            r#"{"hours": [{"from": "9:00", "to": "10:00"}]}"#,
            r#"{"hours": [{"from": "09:00", "to": "10:00", "on": "monday"}]}"#,
            r#"{"hours": []}"#,
            r#"{"posture": {"permissionStrategy": "root"}}"#,
            r#"{"posture": {"sandbox": "off"}}"#,
            r#"{"delegation": "everything"}"#,
            r#"{"readyBy": ["tab"]}"#,
            r#"{"needs": {"a lane": 1}}"#,
            r#"{"allowBoundaryPaths": 1}"#,
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_hours_are_local_minutes_and_may_pass_midnight() {
        let night =
            r#"{"hours": [{"from": "22:00", "to": "06:30"}, {"from": "12:00", "to": "13:00"}]}"#;
        let p = read(night).expect("a policy");
        let at = |h: u32, m: u32| p.minutes_until_open(h * 60 + m);
        assert_eq!([at(22, 0), at(3, 0), at(6, 29), at(12, 59)], [0; 4]);
        assert_eq!([at(6, 30), at(13, 0), at(21, 59)], [330, 540, 1]);
        assert_eq!(read("{}").expect("a policy").minutes_until_open(5), 0);
    }
}
