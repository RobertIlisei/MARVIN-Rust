//! `supervisor-merge.ts`: the user's standing merge authorisation and the holds
//! under it. The pass that merges is another package; nothing here runs git.

use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js, json};
use marvin_sessions::secrets::contains_secret_shape;
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::util::{lock, str_of, warn, write_private};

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
const STATUSES: [&str; 6] = ["merged", "skipped", "failed", "waiting", "running", "held"];
const STAGES: [&str; 4] = ["predicting", "merging", "gate", "advancing"];

static TIME: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^([01][0-9]|2[0-3]):[0-5][0-9]$").ok());

pub fn empty_merge() -> Value {
    json!({"version": 1, "authorisation": null, "ended": null, "holds": [], "branches": [], "running": null})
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
    Some(json!({
        "target": o["target"], "gate": o["gate"], "timeoutMs": o["timeoutMs"], "holds": holds,
        "approvedAt": o["approvedAt"], "approvedBy": "user", "expiresAt": o["expiresAt"],
        "timeZone": o["timeZone"].as_str().map_or_else(String::new, |z| js::slice_to(z, 80)),
    }))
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
    for (key, most) in [("commit", 64), ("report", MAX_REPORT_CHARS)] {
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
    let Some(raw) = fsx::read_text(path)
        .ok()
        .and_then(|t| json::parse(&t))
        .filter(Value::is_object)
    else {
        return empty_merge();
    };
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
            json!({"branch": js::slice_to(branch, 200), "stage": stage, "startedAt": running["startedAt"]})
        }
        _ => Value::Null,
    };
    json!({"version": 1, "authorisation": read_authorisation(&raw["authorisation"]),
        "ended": ended, "holds": holds, "branches": branches, "running": running})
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
    Ok(
        json!({"target": target, "gate": gate, "timeoutMs": timeout, "holds": holds, "validForHours": hours}),
    )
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
        let mut m = self.read_merge(project);
        let out = f(&mut m)?;
        let dir = self.ensure_dir(project)?;
        write_private(&dir.join("merge.json"), &m, Value::is_object)
            .inspect_err(|why| warn(&format!("[supervisor] merge file not saved: {why}")))?;
        self.announce(
            "supervisor.merge",
            json!({"projectId": project, "change": change}),
        );
        Ok(out)
    }

    /// The user's click on the card. The answer is when it expires.
    pub fn approve_merge(&self, project: &str, proposal: &Value) -> Result<String, String> {
        let p = check_merge_proposal(proposal)?;
        let now = self.now_ms();
        let hours = p["validForHours"].as_i64().unwrap_or(0);
        let expires = js::iso(now + hours * 3600 * 1000);
        let zone = js::slice_to(
            &proposal
                .get("timeZone")
                .filter(|z| !z.is_null())
                .map_or_else(String::new, crate::util::show),
            80,
        );
        self.update_merge(project, "approved", |m| {
            m["authorisation"] = json!({
                "target": p["target"], "gate": p["gate"], "timeoutMs": p["timeoutMs"],
                "holds": p["holds"], "approvedAt": js::iso(now), "approvedBy": "user",
                "expiresAt": expires, "timeZone": zone,
            });
            m["ended"] = Value::Null;
            Ok(())
        })?;
        Ok(expires)
    }

    pub fn revoke_merge(&self, project: &str) -> bool {
        let at = self.now_iso();
        self.update_merge(project, "revoked", |m| {
            if m["authorisation"].is_null() {
                return Err(String::new());
            }
            m["ended"] =
                json!({"at": at, "why": "revoked", "target": m["authorisation"]["target"]});
            m["authorisation"] = Value::Null;
            m["running"] = Value::Null;
            Ok(())
        })
        .is_ok()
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

    pub fn merge_view(&self, project: &str) -> Value {
        let m = self.read_merge(project);
        let a = &m["authorisation"];
        let authorisation = if a.is_null() {
            Value::Null
        } else {
            let expired = iso(&a["expiresAt"]).is_some_and(|e| self.now_ms() >= e);
            let seconds = (a["timeoutMs"].as_f64().unwrap_or(0.0) / 1000.0).round();
            json!({"target": a["target"], "gate": a["gate"],
                "timeoutSeconds": crate::util::number(seconds), "holds": a["holds"],
                "approvedAt": a["approvedAt"], "expiresAt": a["expiresAt"],
                "timeZone": a["timeZone"], "expired": expired})
        };
        let mut branches = m["branches"].as_array().cloned().unwrap_or_default();
        branches.reverse();
        json!({"authorisation": authorisation, "ended": m["ended"], "holds": m["holds"],
            "branches": branches, "running": m["running"], "asOf": self.now_iso()})
    }
}
