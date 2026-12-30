//! The token and the state of `supervisor-state.ts` (ADR-0127 §3, §5). The
//! state is held in memory and read from disk only at the start: a later edit
//! of the file does not change what is enforced. The token is never logged.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use marvin_base::paths::{DataDir, is_safe_project_dir};
use marvin_base::{fsx, js, json};
use serde_json::{Map, Value, json};

use super::ledger::{Ledger, private_dir};
use crate::clock::Clock;
use crate::{lock, warn};

pub const TOKEN_HEADER: &str = "x-marvin-supervisor-token";
pub const DELEGATION_LEVELS: [&str; 4] = ["off", "observe", "answer-questions", "answer-confirms"];
pub const AUTONOMY_CATEGORIES: [&str; 4] = ["questions", "nudges", "posture", "confirms"];
const PERSONALITIES: [&str; 3] = ["marvin", "neutral", "ultron"];
const DEFAULT_PERSONALITY: &str = "ultron";
const PAUSE_REASONS: [&str; 6] = [
    "user",
    "kill",
    "budget",
    "breaker",
    "refusals",
    "repeated-failures",
];
pub const MAX_DAILY_BUDGET_USD: f64 = 1_000.0;
pub const MAX_CHARTER_CHARS: usize = 32_000;

pub struct SupervisorState {
    data: DataDir,
    clock: Arc<dyn Clock>,
    states: Mutex<BTreeMap<String, Value>>,
    token: Mutex<Option<String>>,
}

fn default_state(project: &str, now: i64) -> Value {
    let at = js::iso(now);
    json!({
        "version": 1,
        "projectId": project,
        "mode": "off",
        "autonomy": shadow_all(),
        "revision": 0,
        "paused": false,
        "delegation": {},
        "charter": "",
        "charterUpdatedAt": null,
        "personality": DEFAULT_PERSONALITY,
        "caps": {
            "dailyBudgetUsd": 20,
            "maxActionsPerWake": 5,
            "perTabActsPer10Min": 6,
            "globalActsPer10Min": 20,
            "maxTurnsPerWake": 12,
            "debounceMs": 5000,
            "idleMs": 600_000,
        },
        "lastWake": null,
        "supervisorSessionId": null,
        "sdkSessionId": null,
        "sdkSessionStartedAt": null,
        "lastInputTokens": 0,
        "spend": { "day": &at[..10], "usd": 0, "ownUsd": 0, "tabsUsd": 0, "conversationUsd": 0 },
        "pause": null,
        "updatedAt": at,
    })
}

fn shadow_all() -> Value {
    json!({ "questions": "shadow", "nudges": "shadow", "posture": "shadow", "confirms": "shadow" })
}

/// A number as `JSON.stringify` writes it: no `.0` on a whole one.
fn number(n: f64) -> Value {
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    if n.fract() == 0.0 && n.abs() < 9e15 {
        return Value::from(n as i64);
    }
    Value::from(n)
}

fn session_id_shaped(text: &str) -> bool {
    text.len() == 36
        && text
            .chars()
            .all(|c| matches!(c, '0'..='9' | 'a'..='f' | '-'))
}

/// A state file as it is believed: never wider than what it plainly says.
fn sanitize(raw: &Value, project: &str, now: i64) -> Value {
    let mut base = default_state(project, now);
    let Some(r) = raw.as_object() else {
        return base;
    };
    let text = |key: &str| r.get(key).and_then(Value::as_str);
    let mut autonomous = false;
    if let Some(autonomy) = r.get("autonomy").and_then(Value::as_object) {
        for category in AUTONOMY_CATEGORIES {
            if autonomy.get(category).and_then(Value::as_str) == Some("autonomous") {
                base["autonomy"][category] = "autonomous".into();
                autonomous = true;
            }
        }
    }
    if text("mode") == Some("autonomous") && autonomous {
        base["mode"] = "autonomous".into();
    } else {
        base["autonomy"] = shadow_all();
        if text("mode") == Some("shadow") {
            base["mode"] = "shadow".into();
        }
    }
    if let Some(n) = r.get("revision").and_then(Value::as_f64)
        && n >= 0.0
        && n.fract() == 0.0
        && n <= 9_007_199_254_740_991.0
    {
        base["revision"] = number(n);
    }
    if let Some(cap) = r
        .get("caps")
        .and_then(|c| c.get("dailyBudgetUsd"))
        .and_then(Value::as_f64)
        && cap > 0.0
        && cap <= MAX_DAILY_BUDGET_USD
    {
        base["caps"]["dailyBudgetUsd"] = number(cap);
    }
    if let Some(at) = text("charterUpdatedAt") {
        base["charterUpdatedAt"] = at.into();
    }
    if let Some(wake) = r.get("lastWake").and_then(Value::as_object) {
        let field = |key: &str| wake.get(key).and_then(Value::as_str);
        if let (Some(id), Some(at), Some(outcome)) =
            (field("wakeId"), field("at"), field("outcome"))
            && ["ok", "failed", "aborted", "breaker"].contains(&outcome)
        {
            let mut kept = json!({ "wakeId": js::slice_to(id, 64), "at": at, "outcome": outcome });
            if let Some(all) = wake.get("triggers").and_then(Value::as_array) {
                kept["triggers"] = all.iter().filter(|t| t.is_string()).cloned().collect();
            }
            if let Some(error) = wake.get("error")
                && let Some(message) = error.get("message").and_then(Value::as_str)
            {
                let detail = error.get("detail").and_then(Value::as_str).unwrap_or("");
                kept["error"] = json!({
                    "message": js::slice_to(message, 500),
                    "detail": js::slice_to(detail, 2000),
                });
            }
            base["lastWake"] = kept;
        }
    }
    let paused = r.get("paused") == Some(&Value::Bool(true));
    if paused {
        base["paused"] = true.into();
    }
    if let Some(all) = r.get("delegation").and_then(Value::as_object) {
        let kept: Map<String, Value> = all
            .iter()
            .filter(|(id, level)| {
                !id.is_empty()
                    && level
                        .as_str()
                        .is_some_and(|l| DELEGATION_LEVELS.contains(&l))
            })
            .map(|(id, level)| (id.clone(), level.clone()))
            .collect();
        base["delegation"] = Value::Object(kept);
    }
    if let Some(charter) = text("charter") {
        // Whole, however long: what a cut drops may be the limit it sets.
        base["charter"] = charter.into();
    }
    if let Some(p) = text("personality").filter(|p| PERSONALITIES.contains(p)) {
        base["personality"] = p.into();
    }
    if let Some(id) = text("supervisorSessionId").filter(|id| session_id_shaped(id)) {
        base["supervisorSessionId"] = id.into();
    }
    if let Some(id) = text("sdkSessionId").filter(|id| js::len(id) <= 200) {
        base["sdkSessionId"] = id.into();
    }
    if let Some(at) = text("sdkSessionStartedAt") {
        base["sdkSessionStartedAt"] = at.into();
    }
    if let Some(spend) = r.get("spend")
        && let (Some(day), Some(usd)) = (
            spend.get("day").and_then(Value::as_str),
            spend.get("usd").and_then(Value::as_f64),
        )
    {
        let part = |key: &str| {
            spend
                .get(key)
                .and_then(Value::as_f64)
                .map_or(0.0, |v| v.max(0.0))
        };
        let usd = usd.max(0.0);
        let tabs = part("tabsUsd");
        let own = if spend.get("ownUsd").is_none() {
            usd - tabs
        } else {
            part("ownUsd")
        };
        base["spend"] = json!({
            "day": day,
            "usd": number(usd),
            "ownUsd": number(own),
            "tabsUsd": number(tabs),
            "conversationUsd": number(own.min(part("conversationUsd"))),
        });
        // The file lists `tabsUsd` before `ownUsd`.
        if let Some(map) = base["spend"].as_object() {
            let ordered: Map<String, Value> =
                ["day", "usd", "tabsUsd", "ownUsd", "conversationUsd"]
                    .iter()
                    .filter_map(|k| Some(((*k).to_string(), map.get(*k)?.clone())))
                    .collect();
            base["spend"] = Value::Object(ordered);
        }
    }
    if paused {
        let pause = r.get("pause");
        let field = |key: &str| pause.and_then(|p| p.get(key)).and_then(Value::as_str);
        let reason = field("reason")
            .filter(|r| PAUSE_REASONS.contains(r))
            .unwrap_or("user");
        let at = field("at").map_or_else(|| base["updatedAt"].clone(), Value::from);
        let mut kept = json!({ "reason": reason, "at": at });
        if let Some(detail) = field("detail") {
            kept["detail"] = js::slice_to(detail, 500).into();
        }
        base["pause"] = kept;
    }
    let own = base["supervisorSessionId"].as_str().map(str::to_string);
    if let (Some(own), Some(map)) = (own, base["delegation"].as_object_mut()) {
        map.shift_remove(&own);
    }
    base
}

impl SupervisorState {
    pub fn new(data: DataDir, clock: Arc<dyn Clock>) -> Self {
        Self {
            data,
            clock,
            states: Mutex::default(),
            token: Mutex::default(),
        }
    }

    fn root(&self) -> PathBuf {
        self.data.0.join("supervisor")
    }

    /// Reads every project's state and mints this start's token. The answer is
    /// the projects whose supervisor is on.
    pub fn boot(&self, ledger: &Ledger) -> Result<Vec<String>, String> {
        let now = self.clock.now_ms();
        let mut states = BTreeMap::new();
        for name in fsx::read_dir_names(&self.root()).unwrap_or_default() {
            if !is_safe_project_dir(&name) {
                continue;
            }
            let path = self.root().join(&name).join("state.json");
            if let Some(raw) = fsx::read_text(&path).ok().and_then(|t| json::parse(&t)) {
                states.insert(name.clone(), sanitize(&raw, &name, now));
            }
        }
        *lock(&self.states) = states.clone();
        self.mint()?;
        let mut armed = Vec::new();
        for (project, state) in &states {
            if state["mode"] == "off" {
                continue;
            }
            armed.push(project.clone());
            let on: Vec<&str> = AUTONOMY_CATEGORIES
                .into_iter()
                .filter(|c| state["autonomy"][c] == "autonomous")
                .collect();
            if !on.is_empty() {
                ledger.append(
                    project,
                    &json!({
                        "kind": "control",
                        "verb": "boot",
                        "by": "marvin",
                        "tab": null,
                        "wakeId": null,
                        "mode": state["mode"],
                        "reason": format!("restored autonomous categories: {}", on.join(", ")),
                    }),
                );
            }
        }
        Ok(armed)
    }

    fn mint(&self) -> Result<(), String> {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
        private_dir(&self.root())?;
        write_private(&self.root().join("token"), &format!("{token}\n"))?;
        *lock(&self.token) = Some(token);
        Ok(())
    }

    /// The presented token is this start's. Compared in constant time.
    /// `currentSupervisorToken`: for the runtime's own acts, never for an
    /// answer, a log or a transcript.
    pub fn current_token(&self) -> Option<String> {
        lock(&self.token).clone()
    }

    pub fn verify_token(&self, presented: Option<&str>) -> bool {
        let Some(presented) = presented.filter(|p| !p.is_empty()) else {
            return false;
        };
        let held = lock(&self.token);
        let Some(expected) = held.as_deref() else {
            return false;
        };
        let got = js::trim(presented).as_bytes();
        let differ = got
            .iter()
            .zip(expected.as_bytes())
            .fold(0, |all, (a, b)| all | (a ^ b));
        got.len() == expected.len() && differ == 0
    }

    pub fn get(&self, project: &str) -> Value {
        lock(&self.states)
            .get(project)
            .cloned()
            .unwrap_or_else(|| default_state(project, self.clock.now_ms()))
    }

    pub fn delegation(&self, project: &str, session: &str) -> String {
        self.get(project)["delegation"][session]
            .as_str()
            .unwrap_or("off")
            .to_string()
    }

    pub fn is_supervisor_session(&self, session: &str) -> bool {
        !session.is_empty()
            && lock(&self.states)
                .values()
                .any(|s| s["supervisorSessionId"].as_str() == Some(session))
    }

    /// For the package that acts on the state: what it wrote is what is held.
    pub fn commit(&self, project: &str, mut state: Value) -> Result<Value, String> {
        if !is_safe_project_dir(project) {
            return Err(format!("invalid projectId: {project:?}"));
        }
        let file = self.root().join(project).join("state.json");
        let mut states = lock(&self.states);
        // Not taken at the start, and there: what is held is not what it says.
        if !states.contains_key(project) && fsx::read_to_change(&file, Value::is_object)?.is_some()
        {
            return Err(format!(
                "{} could not be read when MARVIN started, so nothing was changed. Restart MARVIN, then try again.",
                file.display()
            ));
        }
        if state["mode"] != "off" {
            let autonomous = AUTONOMY_CATEGORIES
                .iter()
                .any(|c| state["autonomy"][c] == "autonomous");
            state["mode"] = if autonomous { "autonomous" } else { "shadow" }.into();
        }
        let revision = states
            .get(project)
            .unwrap_or(&state)
            .get("revision")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        state["revision"] = (revision + 1).into();
        state["updatedAt"] = js::iso(self.clock.now_ms()).into();
        states.insert(project.into(), state.clone());
        let dir = self.root().join(project);
        private_dir(&self.root())?;
        private_dir(&dir)?;
        fsx::keep_unreadable(&file, Value::is_object)
            .and_then(|()| write_private(&file, &format!("{}\n", json::stringify_pretty(&state))))
            .inspect_err(|why| warn(&format!("[supervisor] state not saved: {why}")))?;
        Ok(state)
    }
}

/// Whole or not at all, and never readable by others.
fn write_private(path: &std::path::Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()))
        .and_then(|()| fs::rename(&tmp, path));
    written.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        fsx::node_error(&e, "open", path)
    })
}
