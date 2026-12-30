//! The user's standing merge (ADR-0134, ADR-0153): one authorisation for each
//! target, what each may ask for, and what the pass keeps about them. The pass
//! itself is `merge_pass`; nothing here runs git.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js, json};
use marvin_sessions::secrets::contains_secret_shape;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::approvals::{Approvals, REVOKED};
use crate::templates::committed;
use crate::util::{digest, lock, str_of, warn, write_private};

pub const MERGE_MAX_EXPIRY_MS: i64 = 14 * 24 * 3600 * 1000;
const MERGE_DEFAULT_VALID_HOURS: i64 = 7 * 24;
const GATE_DEFAULT_TIMEOUT_MS: i64 = 90 * 60 * 1000;
const GATE_MIN_TIMEOUT_MS: i64 = 60 * 1000;
const GATE_MAX_TIMEOUT_MS: i64 = 4 * 3600 * 1000;
const MAX_GATE_CHARS: usize = 1000;
const MAX_HOLDS: usize = 20;
pub const MAX_BRANCH_HOLD_REASON_CHARS: usize = 300;
const MAX_BRANCH_RECORDS: usize = 60;
const MAX_REPORT_CHARS: usize = 3000;
pub const MAX_GROUP: i64 = 20;
const MAX_TARGETS: usize = 8;
const MAX_LINES: usize = 10;
const MAX_SCRIPTS: usize = 5;
const MAX_SCRIPT_FILES: usize = 20;
const MAX_PRIORITY: usize = 50;
const STATUSES: [&str; 6] = ["merged", "skipped", "failed", "waiting", "running", "held"];
const STAGES: [&str; 4] = ["predicting", "merging", "gate", "advancing"];

static TIME: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^([01][0-9]|2[0-3]):[0-5][0-9]$").ok());

pub fn empty_merge() -> Value {
    json!({"version": 1, "authorisation": null, "others": [], "past": [], "ended": null,
        "holds": [], "priority": [], "branches": [], "known": [], "running": null})
}

/// What a text is approved as.
pub fn text_digest(text: &str) -> String {
    digest(text)
}

/// Every authorisation, the oldest first. The first stands on its own in the
/// file and in the view, where a client that knows one target finds it.
pub fn authorisations(m: &Value) -> impl Iterator<Item = &Value> {
    std::iter::once(&m["authorisation"])
        .filter(|a| !a.is_null())
        .chain(m["others"].as_array().into_iter().flatten())
}

fn put_authorisations(m: &mut Value, all: Vec<Value>) {
    let mut all = all.into_iter();
    m["authorisation"] = all.next().unwrap_or(Value::Null);
    m["others"] = all.collect();
}

fn strings(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}

fn names(a: &Value, key: &str, name: &str) -> bool {
    strings(&a[key]).any(|n| n == name)
}

/// Where a branch cut from `base` goes, of the authorisations in force: to the
/// line it was cut from, or to the target that takes that line's tabs. One
/// target alone takes the rest, but nothing from a line whose own authorisation
/// ended.
pub fn target_for<'a>(in_force: &'a [Value], past: &Value, base: &str) -> Option<&'a str> {
    let claimed = in_force
        .iter()
        .find(|a| a["target"] == base)
        .or_else(|| in_force.iter().find(|a| names(a, "takes", base)));
    let of = |a: &'a Value| a["target"].as_str();
    match (claimed, in_force) {
        (Some(a), _) => of(a),
        (None, [only]) if !strings(past).any(|t| t == base) => of(only),
        _ => None,
    }
}

fn iso(v: &Value) -> Option<i64> {
    v.as_str().and_then(js::date_parse)
}

pub fn branch_name_error(name: Option<&str>) -> Option<&'static str> {
    let shaped = name.filter(|n| {
        let b = n.as_bytes();
        (1..=200).contains(&b.len())
            && b[0].is_ascii_alphanumeric()
            && b.iter()
                .all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(c))
    });
    let Some(n) = shaped else {
        return Some("a branch name is 1–200 characters of letters, digits, '.', '_', '-' and '/'");
    };
    (n.contains("..")
        || n.ends_with('/')
        || n.ends_with(".lock")
        || n.contains("//")
        || n.contains("/."))
    .then_some("that is not a valid branch name")
}

pub fn gate_command_error(command: Option<&str>) -> Option<String> {
    let text = command
        .filter(|c| !js::trim(c).is_empty() && js::len(c) <= MAX_GATE_CHARS && !c.contains('\0'));
    match text {
        None => Some(format!("the gate command is 1–{MAX_GATE_CHARS} characters")),
        Some(c) if contains_secret_shape(c) => {
            Some("the command carries a secret-shaped string (ADR-0127 §6)".into())
        }
        Some(_) => None,
    }
}

fn read_hold_rule(o: &Value) -> Option<Value> {
    let glob = o["pathGlob"].as_str().filter(|g| {
        !js::trim(g).is_empty() && js::len(g) <= 200 && !g.contains('\0') && !g.contains("..")
    })?;
    let time = |key: &str| {
        o["window"][key]
            .as_str()
            .filter(|t| TIME.as_ref().is_some_and(|r| r.is_match(t)))
    };
    let (from, to) = (time("from")?, time("to")?);
    (from != to).then(|| json!({"pathGlob": js::trim(glob), "window": {"from": from, "to": to}}))
}

fn hold_rules(raw: Option<&Value>) -> Result<Vec<Value>, String> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let all = raw
        .as_array()
        .filter(|a| a.len() <= MAX_HOLDS)
        .ok_or_else(|| format!("holds is a list of at most {MAX_HOLDS} rules"))?;
    all.iter()
        .map(|r| {
            read_hold_rule(r).ok_or_else(|| {
                "a hold is { pathGlob, window: { from: \"HH:MM\", to: \"HH:MM\" } } — the two times differ".into()
            })
        })
        .collect()
}

/// The names under `key`, or nothing for a list that is none.
fn branch_list(raw: &Value, key: &str) -> Result<Vec<Value>, String> {
    let list = match raw.get(key).filter(|v| !v.is_null()) {
        None => return Ok(Vec::new()),
        Some(v) => v.as_array().filter(|a| a.len() <= MAX_LINES),
    };
    let list = list.ok_or_else(|| format!("{key} is a list of at most {MAX_LINES} branches"))?;
    for name in list {
        if let Some(why) = branch_name_error(name.as_str()) {
            return Err(format!("{key}: {why}"));
        }
        if name.as_str().is_some_and(|n| n.starts_with("marvin/")) || *name == raw["target"] {
            return Err(format!(
                "{key} names other lines, not the target and not a marvin/* branch"
            ));
        }
    }
    Ok(list.clone())
}

/// A file of the project that a conflict script may settle.
fn listed_file(pattern: &Value) -> bool {
    pattern.as_str().is_some_and(|p| {
        (1..=200).contains(&p.len())
            && !p.contains('\0')
            && !p.starts_with(['/', '-'])
            && !p.split('/').any(|part| part == ".." || part == ".git")
            // A list of files, not "everything".
            && p.chars().any(char::is_alphanumeric)
    })
}

fn script_rules(raw: &Value) -> Result<Vec<Value>, String> {
    let list = match raw.get("scripts").filter(|v| !v.is_null()) {
        None => return Ok(Vec::new()),
        Some(v) => v.as_array().filter(|a| a.len() <= MAX_SCRIPTS),
    };
    let list = list.ok_or_else(|| format!("scripts is a list of at most {MAX_SCRIPTS}"))?;
    list.iter()
        .map(|s| {
            let path = s["path"].as_str().filter(|p| !p.is_empty());
            let files = s["files"].as_array().filter(|f| {
                (1..=MAX_SCRIPT_FILES).contains(&f.len()) && f.iter().all(listed_file)
            });
            let (Some(path), Some(files)) = (path, files) else {
                return Err(format!(
                    "a conflict script is {{ path, files }} with 1–{MAX_SCRIPT_FILES} files or patterns inside the project"
                ));
            };
            let mut out = json!({"path": path, "files": files});
            for key in ["digest", "text"] {
                if s[key].is_string() {
                    out[key] = s[key].clone();
                }
            }
            if s["stopped"]["at"].is_string() && s["stopped"]["why"].is_string() {
                out["stopped"] = s["stopped"].clone();
            }
            Ok(out)
        })
        .collect()
}

/// What an authorisation may ask for beside its test. Only what was given is in
/// the answer: without it one branch goes behind one test.
fn options(raw: &Value) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    if let Some(group) = raw.get("group").filter(|v| !v.is_null()) {
        let group = group
            .as_i64()
            .filter(|n| (1..=MAX_GROUP).contains(n))
            .ok_or_else(|| format!("a group is 1–{MAX_GROUP} branches"))?;
        out.insert("group".into(), group.into());
    }
    if let Some(culprit) = raw.get("culprit").filter(|v| !v.is_null()) {
        let culprit = js::trim(culprit.as_str().unwrap_or_default());
        if let Some(why) = gate_command_error(Some(culprit)) {
            return Err(why.replace("the gate command", "the command that names the culprit"));
        }
        out.insert("culprit".into(), culprit.into());
    }
    for key in ["takes", "carries"] {
        let list = branch_list(raw, key)?;
        if !list.is_empty() {
            out.insert(key.into(), list.into());
        }
    }
    let scripts = script_rules(raw)?;
    if !scripts.is_empty() {
        out.insert("scripts".into(), scripts.into());
    }
    Ok(out)
}

/// Why `new` cannot stand beside the others.
fn collision(all: &[Value], new: &Value) -> Option<String> {
    let target = str_of(new, "target");
    for a in all.iter().filter(|a| a["target"] != new["target"]) {
        let other = str_of(a, "target");
        if names(a, "takes", target) || names(new, "takes", other) {
            return Some(format!(
                "a line with its own authorisation keeps its tabs: {target} and {other}"
            ));
        }
        if let Some(line) = strings(&new["takes"]).find(|l| names(a, "takes", l)) {
            return Some(format!("{other} already takes the tabs cut from {line}"));
        }
    }
    // Each merge makes a commit, so lines that carry each other never rest.
    let (mut seen, mut open) = (HashSet::new(), vec![target]);
    while let Some(line) = open.pop() {
        let carries = all
            .iter()
            .filter(|a| a["target"] != new["target"])
            .chain([new])
            .filter(|a| a["target"] == line)
            .flat_map(|a| strings(&a["carries"]));
        for next in carries {
            if next == target {
                return Some(format!(
                    "{target} and {line} would carry each other in a circle"
                ));
            }
            if seen.insert(next) {
                open.push(next);
            }
        }
    }
    None
}

fn read_authorisation(o: &Value) -> Option<Value> {
    if o["approvedBy"] != "user" {
        return None;
    }
    let span = iso(&o["expiresAt"])? - iso(&o["approvedAt"])?;
    if span <= 0 || span > MERGE_MAX_EXPIRY_MS {
        return None;
    }
    if branch_name_error(o["target"].as_str()).is_some()
        || gate_command_error(o["gate"].as_str()).is_some()
    {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    o["timeoutMs"].as_f64().filter(|t| {
        t.fract() == 0.0 && *t >= GATE_MIN_TIMEOUT_MS as f64 && *t <= GATE_MAX_TIMEOUT_MS as f64
    })?;
    let holds = o.get("holds").filter(|h| !h.is_null());
    let holds = hold_rules(holds).ok()?;
    let options = options(o).ok()?;
    let approved = |s: &Value| s["digest"].is_string() && s["text"].is_null();
    if !options
        .get("scripts")
        .and_then(Value::as_array)
        .is_none_or(|all| all.iter().all(approved))
    {
        return None;
    }
    let mut out = json!({
        "target": o["target"], "gate": o["gate"], "timeoutMs": o["timeoutMs"], "holds": holds,
        "approvedAt": o["approvedAt"], "approvedBy": "user", "expiresAt": o["expiresAt"],
        "timeZone": o["timeZone"].as_str().map_or_else(String::new, |z| js::slice_to(z, 80)),
    });
    out.as_object_mut()?.extend(options);
    Some(out)
}

/// The authorisations as they are read: one for each target, and only those
/// that can stand beside the ones before them.
fn read_authorisations(raw: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for a in authorisations(raw).filter_map(read_authorisation) {
        let new = out.iter().all(|o| o["target"] != a["target"]);
        if new && out.len() < MAX_TARGETS && collision(&out, &a).is_none() {
            out.push(a);
        }
    }
    out
}

/// What the target's test said about the target alone.
fn read_known(o: &Value) -> Option<Value> {
    iso(&o["at"])?;
    let texts = ["target", "commit", "test"];
    if !texts.iter().all(|k| o[*k].is_string()) || !o["ok"].is_boolean() {
        return None;
    }
    let mut out = json!({"target": o["target"], "commit": o["commit"], "test": o["test"],
        "ok": o["ok"], "at": o["at"]});
    for (key, most) in [("reason", 600), ("report", MAX_REPORT_CHARS)] {
        if let Some(v) = o[key].as_str() {
            out[key] = js::slice_to(v, most).into();
        }
    }
    Some(out)
}

/// The branches of a move that was about to happen, for the pass after one
/// that was killed in it.
fn read_group(o: &Value) -> Option<Vec<Value>> {
    o["group"]
        .as_array()?
        .iter()
        .map(|m| {
            let (branch, commit) = (m["branch"].as_str()?, m["commit"].as_str()?);
            Some(json!({"branch": branch, "session": m["session"].as_str(), "commit": commit}))
        })
        .collect()
}

fn read_branch_record(o: &Value) -> Option<Value> {
    let (branch, code, reason) = (
        o["branch"].as_str()?,
        o["code"].as_str()?,
        o["reason"].as_str()?,
    );
    iso(&o["at"])?;
    let status = o["status"].as_str().filter(|s| STATUSES.contains(s))?;
    let mut out = Map::new();
    out.insert("branch".into(), js::slice_to(branch, 200).into());
    out.insert("status".into(), status.into());
    out.insert("code".into(), js::slice_to(code, 60).into());
    out.insert("reason".into(), js::slice_to(reason, 600).into());
    out.insert("at".into(), o["at"].clone());
    if let Some(p) = o["prediction"]
        .as_str()
        .filter(|p| ["clean", "conflict", "unknown"].contains(p))
    {
        out.insert("prediction".into(), p.into());
    }
    if let Some(exit) = o.get("gateExit").filter(|v| v.is_number() || v.is_null()) {
        out.insert("gateExit".into(), exit.clone());
    }
    for (key, most) in [
        ("commit", 64),
        ("report", MAX_REPORT_CHARS),
        ("target", 200),
        ("tested", 64),
    ] {
        if let Some(v) = o[key].as_str() {
            out.insert(key.into(), js::slice_to(v, most).into());
        }
    }
    if o["reported"] == "sent" || o["reported"] == "recorded" {
        out.insert("reported".into(), o["reported"].clone());
    }
    if let Some(tab) = o["tab"].as_str() {
        out.insert("tab".into(), js::slice_to(tab, 300).into());
    }
    Some(Value::Object(out))
}

fn read_merge_file(path: &Path) -> Value {
    let raw = fsx::read_text(path).ok().and_then(|t| json::parse(&t));
    raw.filter(Value::is_object)
        .map_or_else(empty_merge, |raw| merge_of(&raw))
}

fn merge_of(raw: &Value) -> Value {
    let ended = &raw["ended"];
    let running = &raw["running"];
    let holds: Vec<Value> = raw["holds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| {
            o["by"] == "supervisor"
                && branch_name_error(o["branch"].as_str()).is_none()
                && !str_of(o, "reason").is_empty()
                && iso(&o["at"]).is_some()
        })
        .take(200)
        .map(|o| {
            json!({"branch": o["branch"],
                "reason": js::slice_to(str_of(o, "reason"), MAX_BRANCH_HOLD_REASON_CHARS),
                "at": o["at"], "by": "supervisor"})
        })
        .collect();
    let mut branches: Vec<Value> = raw["branches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(read_branch_record)
        .collect();
    branches.drain(..branches.len().saturating_sub(MAX_BRANCH_RECORDS));
    let ended = match (
        iso(&ended["at"]),
        ended["why"].as_str(),
        ended["target"].as_str(),
    ) {
        (Some(_), Some(why @ ("revoked" | "expired")), Some(target)) => {
            json!({"at": ended["at"], "why": why, "target": js::slice_to(target, 200)})
        }
        _ => Value::Null,
    };
    let running = match (
        running["branch"].as_str(),
        iso(&running["startedAt"]),
        running["stage"].as_str(),
    ) {
        (Some(branch), Some(_), Some(stage)) if STAGES.contains(&stage) => {
            let mut out = json!({"branch": js::slice_to(branch, 200), "stage": stage, "startedAt": running["startedAt"]});
            if let Some(target) = running["target"].as_str() {
                out["target"] = js::slice_to(target, 200).into();
            }
            if let (Some(group), Some(commit)) = (read_group(running), running["commit"].as_str()) {
                out["group"] = group.into();
                out["commit"] = commit.into();
            }
            out
        }
        _ => Value::Null,
    };
    let listed = |key: &str| raw[key].as_array().into_iter().flatten();
    let priority: Vec<Value> = listed("priority")
        .filter(|o| branch_name_error(o["branch"].as_str()).is_none() && iso(&o["at"]).is_some())
        .take(MAX_PRIORITY)
        .map(|o| json!({"branch": o["branch"], "at": o["at"]}))
        .collect();
    let past: Vec<&Value> = listed("past").filter(|t| t.is_string()).take(100).collect();
    let known: Vec<Value> = listed("known").filter_map(read_known).take(100).collect();
    let mut out = json!({"version": 1, "authorisation": null, "others": [], "past": past,
        "ended": ended, "holds": holds, "priority": priority, "branches": branches,
        "known": known, "running": running});
    put_authorisations(&mut out, read_authorisations(raw));
    out
}

/// What the user writes, checked: the card's proposal without the time zone.
pub fn check_merge_proposal(raw: &Value) -> Result<Value, String> {
    let target = js::trim(str_of(raw, "target"));
    if let Some(why) = branch_name_error(Some(target)) {
        return Err(format!("target: {why}"));
    }
    if target.starts_with("marvin/") {
        return Err(
            "target is the integration branch — not one of MARVIN's own marvin/* branches".into(),
        );
    }
    let gate = js::trim(str_of(raw, "gate"));
    if let Some(why) = gate_command_error(Some(gate)) {
        return Err(why);
    }
    let bounded = |key: &str, default: i64, low: i64, high: i64| -> Option<Value> {
        match raw.get(key) {
            None => Some(default.into()),
            #[allow(clippy::cast_precision_loss)]
            Some(v) => v
                .as_f64()
                .filter(|n| n.fract() == 0.0 && *n >= low as f64 && *n <= high as f64)
                .map(crate::util::number),
        }
    };
    let timeout = bounded(
        "timeoutMs",
        GATE_DEFAULT_TIMEOUT_MS,
        GATE_MIN_TIMEOUT_MS,
        GATE_MAX_TIMEOUT_MS,
    )
    .ok_or_else(|| {
        format!(
            "the gate timeout is {}–{} seconds",
            GATE_MIN_TIMEOUT_MS / 1000,
            GATE_MAX_TIMEOUT_MS / 1000
        )
    })?;
    let max_hours = MERGE_MAX_EXPIRY_MS / 3600 / 1000;
    let hours =
        bounded("validForHours", MERGE_DEFAULT_VALID_HOURS, 1, max_hours).ok_or_else(|| {
            format!("the authorisation is valid for 1–{max_hours} hours (at most 14 days)")
        })?;
    let holds = hold_rules(raw.get("holds"))?;
    let mut out = json!({"target": target, "gate": gate, "timeoutMs": timeout, "holds": holds, "validForHours": hours});
    let mut asked = raw.clone();
    asked["target"] = target.into();
    if let Some(out) = out.as_object_mut() {
        out.extend(options(&asked)?);
    }
    Ok(out)
}

/// What the proposal of a card gives when it is approved at `now`.
fn authorisation_of(proposal: &Value, now: i64) -> Result<Value, String> {
    let p = check_merge_proposal(proposal)?;
    let hours = p["validForHours"].as_i64().unwrap_or(0);
    let zone = proposal.get("timeZone").filter(|z| !z.is_null());
    let zone = zone.map_or_else(String::new, crate::util::show);
    let mut new = json!({
        "target": p["target"], "gate": p["gate"], "timeoutMs": p["timeoutMs"],
        "holds": p["holds"], "approvedAt": js::iso(now), "approvedBy": "user",
        "expiresAt": js::iso(now + hours * 3600 * 1000), "timeZone": js::slice_to(&zone, 80),
    });
    for key in ["group", "culprit", "takes", "carries"] {
        if let Some(v) = p.get(key) {
            new[key] = v.clone();
        }
    }
    if let Some(scripts) = p["scripts"].as_array() {
        new["scripts"] = scripts
            .iter()
            .map(|s| json!({"path": s["path"], "files": s["files"], "digest": s["digest"]}))
            .collect();
    }
    Ok(new)
}

/// Whether the approved proposal gives just this authorisation. A script that
/// was put aside since is still the approved one.
pub(crate) fn gives(proposal: &Value, a: &Value) -> bool {
    let Some(at) = iso(&a["approvedAt"]) else {
        return false;
    };
    let mut a = a.clone();
    let scripts = a.get_mut("scripts").and_then(Value::as_array_mut);
    for script in scripts.into_iter().flatten() {
        if let Some(script) = script.as_object_mut() {
            script.shift_remove("stopped");
        }
    }
    authorisation_of(proposal, at)
        .ok()
        .and_then(|given| read_authorisation(&given))
        .is_some_and(|given| given == a)
}

impl Supervisor {
    pub fn read_merge(&self, project: &str) -> Value {
        match self.dir(project) {
            Some(dir) => read_merge_file(&dir.join("merge.json")),
            None => empty_merge(),
        }
    }

    /// One read, change and write under the lock. A refusal writes nothing.
    pub fn update_merge<T>(
        &self,
        project: &str,
        change: &str,
        f: impl FnOnce(&mut Value) -> Result<T, String>,
    ) -> Result<T, String> {
        let _held = lock(&self.merge_file);
        let file = self.dir(project).ok_or("invalid projectId")?;
        let file = file.join("merge.json");
        let held = fsx::read_to_change(&file, Value::is_object)?;
        let mut m = held.map_or_else(empty_merge, |raw| merge_of(&raw));
        let out = f(&mut m)?;
        self.ensure_dir(project)?;
        write_private(&file, &m, Value::is_object)
            .inspect_err(|why| warn(&format!("[supervisor] merge file not saved: {why}")))?;
        self.announce(
            "supervisor.merge",
            json!({"projectId": project, "change": change}),
        );
        Ok(out)
    }

    /// Why a proposal cannot stand beside the authorisations there are.
    pub(crate) fn merge_collision(&self, project: &str, proposal: &Value) -> Option<String> {
        let m = self.read_merge(project);
        let all: Vec<Value> = authorisations(&m).cloned().collect();
        collision(&all, proposal)
    }

    /// The user's click on the card. The answer is when it expires.
    pub fn approve_merge(&self, project: &str, proposal: &Value) -> Result<String, String> {
        let new = authorisation_of(proposal, self.now_ms())?;
        let expires = str_of(&new, "expiresAt").to_string();
        if let Some(scripts) = new["scripts"].as_array() {
            let work_dir = self.work_dir(project).ok_or("no such project")?;
            for s in scripts {
                let path = str_of(s, "path");
                if digest(&committed(&work_dir, path)?) != str_of(s, "digest") {
                    return Err(format!(
                        "{path} is not the text on the card; propose it again"
                    ));
                }
            }
        }
        let target = new["target"].clone();
        self.update_merge(project, "approved", |m| {
            let mut all: Vec<Value> = authorisations(m).cloned().collect();
            if let Some(why) = collision(&all, &new) {
                return Err(why);
            }
            match all.iter().position(|a| a["target"] == new["target"]) {
                Some(at) => all[at] = new,
                None if all.len() >= MAX_TARGETS => {
                    return Err(format!("at most {MAX_TARGETS} targets are kept"));
                }
                None => all.push(new),
            }
            put_authorisations(m, all);
            m["ended"] = Value::Null;
            if let Some(past) = m["past"].as_array_mut() {
                past.retain(|t| *t != target);
            }
            Ok(())
        })?;
        Ok(expires)
    }

    /// Ends the authorisations `ends` names. The answer: their targets.
    pub(crate) fn end_merge(
        &self,
        project: &str,
        why: &str,
        ends: impl Fn(&Value) -> bool,
    ) -> Vec<String> {
        let at = self.now_iso();
        let ended = self.update_merge(project, why, |m| {
            let (gone, left): (Vec<Value>, Vec<Value>) =
                authorisations(m).cloned().partition(&ends);
            let gone: Vec<String> = gone.iter().map(|a| str_of(a, "target").into()).collect();
            let Some(last) = gone.last() else {
                return Err(String::new());
            };
            m["ended"] = json!({"at": at, "why": why, "target": last});
            // One that is about to move, or has, is for the next pass to finish.
            let of = m["running"]["target"].as_str();
            if of.is_none_or(|t| gone.iter().any(|g| g == t))
                && m["running"]["stage"] != "advancing"
            {
                m["running"] = Value::Null;
            }
            if let Some(past) = m["past"].as_array_mut() {
                past.retain(|t| !gone.iter().any(|g| *t == g.as_str()));
                past.extend(gone.iter().map(|g| g.as_str().into()));
            }
            put_authorisations(m, left);
            Ok(gone)
        });
        let ended = ended.unwrap_or_default();
        if why == "revoked" && !ended.is_empty() {
            self.merge_line(
                project,
                json!({"verb": REVOKED, "decision": "drop", "targets": ended,
                    "reason": format!("the standing merge into {} was taken back", ended.join(", ")),
                    "reasonCode": "revoked"}),
            );
        }
        ended
    }

    /// Every target. False when there was none.
    pub fn revoke_merge(&self, project: &str) -> bool {
        !self.end_merge(project, "revoked", |_| true).is_empty()
    }

    pub fn revoke_target(&self, project: &str, target: &str) -> bool {
        !self
            .end_merge(project, "revoked", |a| a["target"] == target)
            .is_empty()
    }

    /// Those in force now, the oldest first.
    pub(crate) fn in_force(&self, project: &str, m: &Value) -> Vec<Value> {
        let now = self.now_ms();
        let all = authorisations(m)
            .filter(|a| iso(&a["expiresAt"]).is_some_and(|until| now < until))
            .cloned()
            .collect();
        self.approved_merges(project, all)
    }

    /// The user puts a branch before all others, or back among them.
    pub fn set_priority(&self, project: &str, branch: &str, on: bool) -> Result<(), String> {
        if branch_name_error(Some(branch)).is_some() {
            return Err("that is not a branch name".into());
        }
        let at = self.now_iso();
        self.update_merge(project, "priority", |m| {
            let Some(list) = m["priority"].as_array_mut() else {
                return Err("the list of priority branches cannot be read".into());
            };
            list.retain(|p| p["branch"] != branch);
            if on && list.len() >= MAX_PRIORITY {
                return Err(format!("at most {MAX_PRIORITY} branches have priority"));
            }
            if on {
                list.push(json!({"branch": branch, "at": at}));
            }
            Ok(())
        })
    }

    /// The user asks for a second look: what was tested counts as untested.
    pub fn forget_tests(&self, project: &str) {
        let _ = self.update_merge(project, "retry", |m| {
            m["known"] = json!([]);
            for b in m["branches"].as_array_mut().into_iter().flatten() {
                if let Some(b) = b.as_object_mut() {
                    b.shift_remove("tested");
                }
            }
            Ok(())
        });
    }

    fn drop_holds(&self, project: &str, branch: &str) -> bool {
        let mut done = false;
        let _ = self.update_merge(project, "released", |m| {
            if let Some(holds) = m["holds"].as_array_mut() {
                let before = holds.len();
                holds.retain(|h| h["branch"] != branch);
                done = holds.len() < before;
            }
            Ok(())
        });
        done
    }

    pub fn release_hold_as_user(&self, project: &str, branch: &str) -> bool {
        self.drop_holds(project, branch)
    }

    pub fn hold_branch(&self, project: &str, branch: &str, reason: &str) -> Result<(), String> {
        if branch_name_error(Some(branch)).is_some() {
            return Err("that is not a branch name".into());
        }
        let at = self.now_iso();
        self.update_merge(project, "held", |m| {
            if m["authorisation"].is_null() {
                return Err("there is no merge authorisation to hold a branch under".into());
            }
            let Some(holds) = m["holds"].as_array_mut() else {
                return Err("there is no merge authorisation to hold a branch under".into());
            };
            if holds.iter().any(|h| h["branch"] == branch) {
                return Err(format!("\"{branch}\" is already held"));
            }
            holds.push(json!({"branch": branch,
                "reason": js::slice_to(reason, MAX_BRANCH_HOLD_REASON_CHARS),
                "at": at, "by": "supervisor"}));
            Ok(())
        })
    }

    /// The supervisor's own hold, which is every hold there is: no other writer.
    pub fn release_own_hold(&self, project: &str, branch: &str) -> Result<(), String> {
        let mine = self.read_merge(project)["holds"]
            .as_array()
            .is_some_and(|h| {
                h.iter()
                    .any(|h| h["branch"] == branch && h["by"] == "supervisor")
            });
        if !mine {
            return Err(format!("no hold of yours on \"{branch}\""));
        }
        self.drop_holds(project, branch);
        Ok(())
    }

    fn view_of(&self, m: &Value, a: &Value, approvals: &Approvals) -> Value {
        let expired = iso(&a["expiresAt"]).is_some_and(|e| self.now_ms() >= e);
        let seconds = (a["timeoutMs"].as_f64().unwrap_or(0.0) / 1000.0).round();
        let mut out = json!({"target": a["target"], "gate": a["gate"],
            "timeoutSeconds": crate::util::number(seconds), "holds": a["holds"],
            "approvedAt": a["approvedAt"], "expiresAt": a["expiresAt"],
            "timeZone": a["timeZone"], "expired": expired});
        for key in ["group", "culprit", "takes", "carries", "scripts"] {
            if let Some(v) = a.get(key) {
                out[key] = v.clone();
            }
        }
        let known = m["known"].as_array().into_iter().flatten();
        let mut red = known.filter(|k| k["target"] == a["target"] && k["ok"] == false);
        out["red"] = red.next().cloned().unwrap_or(Value::Null);
        if let Some(why) = approvals.merge_refused(a).filter(|_| !expired) {
            out["refused"] = why.into();
        }
        out
    }

    pub fn merge_view(&self, project: &str) -> Value {
        let m = self.read_merge(project);
        let approvals = self.approvals(project);
        let all: Vec<Value> = authorisations(&m)
            .map(|a| self.view_of(&m, a, &approvals))
            .collect();
        let mut branches = m["branches"].as_array().cloned().unwrap_or_default();
        branches.reverse();
        json!({"authorisation": all.first(), "authorisations": all, "ended": m["ended"],
            "holds": m["holds"], "priority": m["priority"], "branches": branches,
            "running": m["running"], "asOf": self.now_iso()})
    }
}
