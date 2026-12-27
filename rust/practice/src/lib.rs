//! The practice loop's rule table (`practice.ts`, the rule part): the rules the
//! user accepted, the hand-written gates as rows, and how a tool call is judged
//! against them. Running the loop, scoring and drafting are not here.
//!
//! The file is read by modification time; every change keeps the fields and key
//! order it does not touch.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod jsre;
mod shape;
pub mod store;
#[rustfmt::skip]
mod texts;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use marvin_base::{file_lock, fsx, js, json, path_glob};
use marvin_graph::areas::Areas;
use serde_json::{Map, Value};

pub use shape::{
    PLAN_SHAPE_MIN_STEPS, PlanShape, Shape, classify_plan, classify_plan_shape, plan_steps_of,
};

/// Denies per rule per turn before the call is let through and logged.
pub const PRACTICE_RULE_MAX_DENIES: u32 = 2;

pub const BUILTIN_RULE_IDS: [&str; 10] = [
    "builtin:graphify-first",
    "builtin:graph-drift-deny",
    "builtin:advisor-on-adr",
    "builtin:ship-review",
    "builtin:graph-pointer",
    "builtin:plan-spine",
    "builtin:go-ahead",
    "builtin:prose-question",
    "builtin:skills-named",
    "builtin:skills-first",
];

const SKILL_NAME_MAX: usize = 80;
const RULE_SKILLS_MAX: usize = 10;
/// A pattern that matches nothing.
const NEVER: &str = "(?!)";

/// The message a built-in row is created with.
pub fn builtin_seed_message(id: &str) -> Option<&'static str> {
    Some(match id {
        "builtin:graphify-first" => texts::SEED_GRAPH_FIRST,
        "builtin:graph-drift-deny" => texts::SEED_DRIFT,
        "builtin:advisor-on-adr" => texts::SEED_ADVISOR,
        "builtin:ship-review" => texts::SEED_SHIP,
        "builtin:graph-pointer" => texts::SEED_POINTER,
        "builtin:plan-spine" => texts::SEED_SPINE,
        "builtin:go-ahead" => texts::SEED_GO_AHEAD,
        "builtin:skills-named" => texts::SEED_SKILLS_NAMED,
        "builtin:skills-first" => texts::SEED_SKILLS_FIRST,
        "builtin:prose-question" => texts::SEED_PROSE,
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinGate {
    /// `prompt`, `nudge` or `deny`; anything else acts as `deny`.
    pub tier: String,
    /// The user's text when it differs from the seed.
    pub message: Option<String>,
    pub off: bool,
}

fn native_gate(id: &str) -> BuiltinGate {
    let nudge = matches!(
        id,
        "builtin:graph-pointer" | "builtin:go-ahead" | "builtin:prose-question"
    );
    BuiltinGate {
        tier: if nudge { "nudge" } else { "deny" }.into(),
        message: None,
        off: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    Fired,
    Bypass,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub rule_id: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleResult {
    pub deny: Option<Said>,
    pub nudges: Vec<Said>,
    /// Denies skipped because the per-turn cap was reached.
    pub bypassed: Vec<String>,
}

/// What a call looks like to a rule. The closures are asked only by a rule that
/// needs the answer.
pub struct RuleCtx<'a> {
    pub project_id: &'a str,
    pub tool_name: &'a str,
    pub input: &'a Value,
    /// `sourceFilesRead`, `graphCallCount`, `novelFilesSinceGraph`, `editedFiles`.
    pub counters: [(&'static str, f64); 4],
    pub has_skill_run: &'a dyn Fn(&str) -> bool,
    pub boundary_hit: &'a dyn Fn() -> bool,
    /// The files the call's commit would seal; `None` when it is no commit.
    pub commit_files: &'a dyn Fn() -> Option<Vec<String>>,
    pub areas: &'a dyn Fn() -> Option<Arc<Areas>>,
    pub measure: bool,
}

/// How often each rule has already spoken in this turn.
#[derive(Debug, Default)]
pub struct Spoken {
    pub denies: HashMap<String, u32>,
    pub nudges: HashSet<String>,
}

type Gates = HashMap<String, BuiltinGate>;

/// `<data>/practice/rules.json`.
pub struct Rules {
    path: PathBuf,
    gates: Mutex<Option<(u64, Arc<Gates>)>>,
}

fn is_skill(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() <= SKILL_NAME_MAX
        && b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(c))
}

/// The lists of a trigger that reach a matcher, clamped. A list the user wrote
/// with nothing valid left must not widen the rule: it never fires.
pub fn sanitize_trigger(trigger: &Value) -> Value {
    let Some(map) = trigger.as_object() else {
        return trigger.clone();
    };
    let mut out = map.clone();
    if let Some(raw) = map.get("paths") {
        let paths = path_glob::sanitize_globs(raw);
        out.shift_remove("paths");
        if paths.is_empty() {
            out.insert("tool".into(), NEVER.into());
        } else {
            out.insert("paths".into(), paths.into());
        }
    }
    if let Some(raw) = map.get("requireSkillThisSession") {
        let skills: Vec<&str> = raw
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| is_skill(s))
            .take(RULE_SKILLS_MAX)
            .collect();
        out.shift_remove("requireSkillThisSession");
        if !skills.is_empty() {
            out.insert("requireSkillThisSession".into(), skills.into());
        } else if raw.as_array().is_some_and(|a| !a.is_empty()) {
            out.insert("tool".into(), NEVER.into());
        }
    }
    Value::Object(out)
}

fn text<'a>(rule: &'a Value, key: &str) -> &'a str {
    rule.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Active rules that apply to a project: its own plus the global ones.
fn applies(rule: &Value, project_id: &str) -> bool {
    text(rule, "status") == "active"
        && match rule.get("scope").and_then(|s| s.get("projectId")) {
            Some(Value::Null) => true,
            Some(Value::String(p)) => p == project_id,
            _ => false,
        }
}

fn is_builtin(rule: &Value) -> bool {
    json::truthy(rule.get("builtin"))
}

fn trigger_of(rule: &Value) -> Option<&Value> {
    rule.get("trigger").filter(|t| json::truthy(Some(t)))
}

/// A `deny` without a machine-checkable discharge is enforced at `nudge`.
pub fn effective_tier(rule: &Value) -> &str {
    let tier = text(rule, "tier");
    if is_builtin(rule) {
        return tier;
    }
    let trigger = trigger_of(rule);
    if tier == "deny" {
        let discharge = trigger
            .and_then(|t| t.get("requireSkillThisSession"))
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        return if discharge { "deny" } else { "nudge" };
    }
    if tier == "nudge" && trigger.is_none() {
        return "prompt";
    }
    tier
}

fn condition_holds(c: &Value, ctx: &RuleCtx) -> bool {
    let counter = text(c, "counter");
    let have = ctx
        .counters
        .iter()
        .find(|(name, _)| *name == counter)
        .map_or(0.0, |(_, v)| *v);
    let want = c.get("value").and_then(Value::as_f64).unwrap_or(f64::NAN);
    match text(c, "op") {
        "gte" => have >= want,
        "lte" => have <= want,
        _ => have == want,
    }
}

/// `String(value)` for what a hand-edited trigger may hold.
fn pattern_source(value: Option<&Value>) -> Option<String> {
    Some(match value {
        None => "(?:)".into(),
        Some(Value::String(s)) => s.clone(),
        Some(v @ (Value::Null | Value::Bool(_) | Value::Number(_))) => json::stringify(v),
        Some(_) => return None,
    })
}

fn test(source: &str, dot_all: bool, against: &str) -> bool {
    if source == NEVER {
        return false;
    }
    jsre::Pattern::new(source, dot_all).is_some_and(|p| p.test(against))
}

fn trigger_matches(t: &Value, ctx: &RuleCtx) -> bool {
    let Some(tool) = pattern_source(t.get("tool")) else {
        return false;
    };
    if !test(&tool, false, ctx.tool_name) {
        return false;
    }
    if json::truthy(t.get("field")) && json::truthy(t.get("pattern")) {
        let value = match ctx.input.get(text(t, "field")) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => json::stringify(v),
            None => String::new(),
        };
        let Some(pattern) = pattern_source(t.get("pattern")) else {
            return false;
        };
        if !test(&pattern, true, &value) {
            return false;
        }
    }
    if json::truthy(t.get("conditions")) {
        let Some(all) = t.get("conditions").and_then(Value::as_array) else {
            return false;
        };
        if !all.iter().all(|c| c.is_object() && condition_holds(c, ctx)) {
            return false;
        }
    }
    if let Some(skills) = t
        .get("requireSkillThisSession")
        .filter(|v| json::truthy(Some(v)))
    {
        let Some(skills) = skills.as_array() else {
            return false;
        };
        if skills
            .iter()
            .filter_map(Value::as_str)
            .any(|s| (ctx.has_skill_run)(s))
        {
            return false;
        }
    }
    if json::truthy(t.get("boundaryPaths")) && !(ctx.boundary_hit)() {
        return false;
    }
    let paths: Vec<String> = t
        .get("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if !paths.is_empty()
        && !(ctx.commit_files)()
            .is_some_and(|files| files.iter().any(|f| path_glob::matches_any_glob(f, &paths)))
    {
        return false;
    }
    if json::truthy(t.get("planShape")) {
        let steps = plan_steps_of(ctx.input.get("todos").unwrap_or(&Value::Null));
        if steps.len() < PLAN_SHAPE_MIN_STEPS {
            return false;
        }
        let shape = classify_plan_shape(&steps, (ctx.areas)().as_deref());
        if t.get("planShape").and_then(Value::as_str) != Some(shape.as_str()) {
            return false;
        }
    }
    true
}

impl Rules {
    pub fn new(data_dir: &Path) -> Rules {
        Rules {
            path: data_dir.join("practice").join("rules.json"),
            gates: Mutex::new(None),
        }
    }

    /// The rows as stored, their triggers clamped. Unreadable is empty.
    pub fn read(&self) -> Vec<Value> {
        let file = fsx::read_text(&self.path)
            .ok()
            .and_then(|t| json::parse(&t));
        let rules = file.and_then(|mut f| f.get_mut("rules").map(Value::take));
        let Some(Value::Array(mut rules)) = rules else {
            return Vec::new();
        };
        for rule in &mut rules {
            if let Some(trigger) = trigger_of(rule).map(sanitize_trigger)
                && let Some(map) = rule.as_object_mut()
            {
                map.insert("trigger".into(), trigger);
            }
        }
        rules
    }

    /// Read, change and write the rows with no other writer in between, in
    /// this process or another. `change` says whether to write.
    pub fn update<T>(&self, change: impl FnOnce(&mut Vec<Value>) -> (T, bool)) -> io::Result<T> {
        let _held = file_lock::hold(&self.path)?;
        let mut rules = self.read();
        let (answer, changed) = change(&mut rules);
        if changed {
            let mut file = Map::new();
            file.insert("version".into(), 1.into());
            file.insert("rules".into(), Value::Array(rules));
            // What is no JSON at all, `store::write` keeps aside itself.
            if marvin_base::fsx::read_text(&self.path)
                .is_ok_and(|t| marvin_base::json::parse(&t).is_some())
            {
                marvin_base::fsx::keep_unreadable(&self.path, |v| v["rules"].is_array());
            }
            store::write(&self.path, &Value::Object(file))?;
        }
        Ok(answer)
    }

    /// What the row says about a built-in gate. Missing file or row is native.
    pub fn builtin(&self, id: &str) -> BuiltinGate {
        let Ok(meta) = fs::metadata(&self.path) else {
            return native_gate(id);
        };
        let mtime = fsx::mtime_ms(&meta).to_bits();
        let mut cache = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
        let gates = match &*cache {
            Some((at, gates)) if *at == mtime => gates.clone(),
            _ => {
                let gates: Gates = self
                    .read()
                    .iter()
                    .filter(|r| is_builtin(r))
                    .map(|r| {
                        let id = text(r, "id").to_string();
                        let message = text(r, "message");
                        let edited = builtin_seed_message(&id)
                            .is_none_or(|seed| js::trim(message) != js::trim(seed));
                        let gate = BuiltinGate {
                            tier: text(r, "tier").to_string(),
                            message: edited.then(|| message.to_string()),
                            off: text(r, "status") != "active",
                        };
                        (id, gate)
                    })
                    .collect();
                let gates = Arc::new(gates);
                *cache = Some((mtime, gates.clone()));
                gates
            }
        };
        gates.get(id).cloned().unwrap_or_else(|| native_gate(id))
    }

    /// The `## Practice rules` block of the system prompt; empty when none.
    pub fn prompt_block(&self, project_id: &str) -> String {
        let lines: Vec<String> = self
            .read()
            .iter()
            .filter(|r| applies(r, project_id) && effective_tier(r) == "prompt")
            .map(|r| format!("- **{}.** {}", text(r, "title"), text(r, "message")))
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        format!("{}{}", texts::PROMPT_BLOCK, lines.join("\n"))
    }

    /// The accepted rules against one call.
    pub fn evaluate(&self, ctx: &RuleCtx, spoken: &mut Spoken) -> RuleResult {
        let mut result = RuleResult::default();
        for rule in self.read().iter().filter(|r| applies(r, ctx.project_id)) {
            if is_builtin(rule) {
                continue;
            }
            let Some(trigger) = trigger_of(rule) else {
                continue;
            };
            let tier = effective_tier(rule);
            if tier == "prompt" || !trigger_matches(trigger, ctx) {
                continue;
            }
            let id = text(rule, "id").to_string();
            let said = Said {
                rule_id: id.clone(),
                message: text(rule, "message").to_string(),
            };
            if tier == "deny" && !ctx.measure {
                let n = spoken.denies.entry(id.clone()).or_insert(0);
                if *n >= PRACTICE_RULE_MAX_DENIES {
                    result.bypassed.push(id);
                    continue;
                }
                *n += 1;
                result.deny.get_or_insert(said);
                continue;
            }
            if spoken.nudges.insert(id) {
                result.nudges.push(said);
            }
        }
        result
    }

    /// Count a fire or a bypass on the rule's row. Best effort.
    pub fn note(&self, rule_id: &str, kind: Note) {
        let _ = self.update(|rules| {
            let Some(metrics) = rules
                .iter_mut()
                .find(|r| text(r, "id") == rule_id)
                .and_then(|r| r.get_mut("metrics"))
                .and_then(Value::as_object_mut)
            else {
                return ((), false);
            };
            let key = match kind {
                Note::Fired => "fired",
                Note::Bypass => "bypasses",
            };
            let n = metrics.get(key).and_then(Value::as_f64).unwrap_or(0.0) + 1.0;
            metrics.insert(key.into(), n.into());
            if kind == Note::Fired {
                metrics.insert("lastFiredAt".into(), js::now_iso().into());
            }
            ((), true)
        });
    }
}
