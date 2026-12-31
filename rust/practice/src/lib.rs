//! The practice loop's rule table (`practice.ts`, the rule part): the rules the
//! user accepted, the hand-written gates as rows, and how a tool call is judged
//! against them. Running the loop, scoring and drafting are not here.
//!
//! The file is read by modification time; every change keeps the fields and key
//! order it does not touch.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod jsre;
pub mod sets;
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
/// The longest pattern the form takes.
pub const PATTERN_MAX: usize = 200;

const GRAPH_TOOLS: &str = "mcp__marvin-graph__";

/// Whether a tool call asks the code graph. The one place that knows the names.
pub fn asks_the_graph(tool: &str) -> bool {
    tool.starts_with(GRAPH_TOOLS)
}

/// Whether it asks what a whole change reaches.
pub fn asks_for_the_impact(tool: &str) -> bool {
    asks_the_graph(tool) && tool.ends_with("__graph_change_impact")
}

/// A stored message may name a graph tool that is no longer offered: the text
/// stays the user's, and says beside it what to call.
fn to_say(message: &str) -> String {
    match marvin_graph::names::explained(message) {
        Some(now) => format!("{message}\n\n({now})"),
        None => message.to_string(),
    }
}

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

/// That text as the user reads it. Some of them end with when the rule gives
/// way or how firm it is, which is the user's to change.
pub fn builtin_shown_message(id: &str) -> Option<&'static str> {
    let seed = builtin_seed_message(id)?;
    Some(
        [" Two refusals", " Ships at nudge"]
            .iter()
            .fold(seed, |text, end| {
                text.split_once(end).map_or(text, |(t, _)| t)
            }),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinGate {
    /// `prompt`, `nudge` or `deny`; anything else acts as `deny`.
    pub tier: String,
    /// The user's text when it differs from the seed.
    pub message: Option<String>,
    pub off: bool,
    /// `always`, or `twice` when the user lets the rule give way. Nothing for a
    /// rule that has no such choice.
    pub brake: Option<String>,
}

impl BuiltinGate {
    /// The rule is on and refuses.
    pub fn stops(&self) -> bool {
        !self.off && self.tier != "nudge" && self.tier != "prompt"
    }

    /// A stop that lets nothing through until its rule is met.
    pub fn always(&self) -> bool {
        self.tier == "deny" && self.brake.as_deref() == Some("always")
    }
}

/// The brake a rule is built with: it stops every time where it may.
fn native_brake(id: &str) -> Option<String> {
    let always = sets::working(id).is_some_and(|w| w.can_always);
    always.then(|| "always".into())
}

/// A row for one of MARVIN's rules with a state or a tier that is none.
fn means_nothing(row: &Value) -> bool {
    is_builtin(row)
        && !(["active", "retired"].contains(&text(row, "status"))
            && sets::TIERS.contains(&text(row, "tier")))
}

fn native_gate(id: &str) -> BuiltinGate {
    BuiltinGate {
        tier: sets::working(id).map_or("deny", |w| w.tier).into(),
        message: None,
        off: false,
        brake: native_brake(id),
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// The user wrote it, rather than accepted what the practice loop found.
    pub written: bool,
    /// Any one of these lifts it.
    pub skills: Vec<String>,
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

/// `rules.json`, `sets.json` and `counts.json` in `<data>/practice/`.
pub struct Rules {
    path: PathBuf,
    gates: Mutex<Option<(u64, Arc<Gates>)>>,
    sets_path: PathBuf,
    sets: Mutex<Option<(u64, Value)>>,
    counts_path: PathBuf,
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

/// A skill lifts the rule: a way to meet it that the engine can see.
pub fn has_discharge(trigger: Option<&Value>) -> bool {
    trigger
        .and_then(|t| t.get("requireSkillThisSession"))
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
}

/// How often a `deny` holds in a turn (ADR-0156 rule 5): `always`, only where
/// a skill lifts it, or `twice` and then through.
fn always_stops(rule: &Value) -> bool {
    text(rule, "brake") == "always" && has_discharge(trigger_of(rule))
}

/// A `deny` without a machine-checkable discharge is enforced at `nudge`,
/// unless its row says that it lets a call through after two refusals.
pub fn effective_tier(rule: &Value) -> &str {
    let tier = text(rule, "tier");
    if is_builtin(rule) {
        return tier;
    }
    let trigger = trigger_of(rule);
    if tier == "deny" {
        let passes = has_discharge(trigger) || text(rule, "brake") == "twice";
        return match trigger {
            Some(_) if passes => "deny",
            _ => "nudge",
        };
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
    jsre::cached(source, dot_all).is_some_and(|p| p.test(against))
}

/// Whether the form may take this pattern: short, and matched in linear time,
/// so nothing a rule carries can hold up a call.
pub fn linear_pattern(source: &str) -> Result<(), String> {
    if js::len(source) > PATTERN_MAX {
        return Err(format!(
            "the pattern is too long (at most {PATTERN_MAX} characters)"
        ));
    }
    if jsre::is_linear(source) {
        Ok(())
    } else {
        Err(
            "this pattern cannot be used: it is not one, it is too large, or it \
             needs to look back (no lookaround, no backreference)"
                .into(),
        )
    }
}

/// Whether a trigger matches one call, as an accepted rule would ask it.
pub fn matches(trigger: &Value, ctx: &RuleCtx) -> bool {
    trigger_matches(&sanitize_trigger(trigger), ctx)
}

fn trigger_matches(t: &Value, ctx: &RuleCtx) -> bool {
    let Some(tool) = pattern_source(t.get("tool")) else {
        return false;
    };
    // A pattern written for the former name of a graph tool still means its call.
    let formerly = || {
        ctx.tool_name
            .strip_prefix(GRAPH_TOOLS)
            .into_iter()
            .flat_map(|name| marvin_graph::names::before(name, ctx.input))
            .any(|name| test(&tool, false, &format!("{GRAPH_TOOLS}{name}")))
    };
    if !test(&tool, false, ctx.tool_name) && !formerly() {
        return false;
    }
    if json::truthy(t.get("field")) && json::truthy(t.get("pattern")) {
        // One field, or the first of several that the call has.
        let field = match t.get("field").and_then(Value::as_array) {
            Some(all) => all
                .iter()
                .filter_map(Value::as_str)
                .find(|f| ctx.input.get(f).is_some())
                .unwrap_or_default(),
            None => text(t, "field"),
        };
        let value = match ctx.input.get(field) {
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
        let dir = data_dir.join("practice");
        Rules {
            path: dir.join("rules.json"),
            gates: Mutex::new(None),
            sets_path: dir.join("sets.json"),
            sets: Mutex::new(None),
            counts_path: dir.join("counts.json"),
        }
    }

    /// The rows as stored, their triggers clamped. Unreadable is empty.
    pub fn read(&self) -> Vec<Value> {
        Self::rows(store::read(&self.path).ok().flatten())
    }

    fn rows(file: Option<Value>) -> Vec<Value> {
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

    /// The newest rules file that was damaged and is kept beside the present
    /// one, with the time it was put there. The rules in it do not work.
    pub fn kept(&self) -> Option<(PathBuf, i64)> {
        let dir = self.path.parent()?;
        fsx::read_dir_names(dir)
            .ok()?
            .into_iter()
            .filter_map(|name| {
                let rest = name.strip_prefix("rules.json.")?;
                let at = rest
                    .strip_prefix("damaged-")
                    .or_else(|| rest.strip_prefix("unreadable-"))?;
                Some((dir.join(&name), at.parse().ok()?))
            })
            .max_by_key(|(_, at)| *at)
    }

    /// Read, change and write the rows with no other writer in between, in
    /// this process or another. `change` says whether to write. A file that is
    /// there and cannot be read is an error: it was not empty.
    pub fn update<T>(&self, change: impl FnOnce(&mut Vec<Value>) -> (T, bool)) -> io::Result<T> {
        let _held = file_lock::hold(&self.path)?;
        let held = store::read(&self.path)?;
        let is_json = held.is_some();
        let mut rules = Self::rows(held);
        let (answer, changed) = change(&mut rules);
        if changed {
            let mut file = Map::new();
            file.insert("version".into(), 1.into());
            file.insert("rules".into(), Value::Array(rules));
            // What is no JSON at all, `store::write` keeps aside itself.
            if is_json {
                fsx::keep_unreadable(&self.path, |v| v["rules"].is_array())
                    .map_err(io::Error::other)?;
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
        let mut cache = locked(&self.gates);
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
                        let edited = [builtin_seed_message(&id), builtin_shown_message(&id)]
                            .into_iter()
                            .flatten()
                            .all(|built| js::trim(message) != js::trim(built));
                        let gate = BuiltinGate {
                            // Only what means "off" switches a rule off.
                            tier: sets::level(&id, text(r, "tier")),
                            message: edited.then(|| to_say(message)),
                            off: text(r, "status") == "retired",
                            brake: native_brake(&id),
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
        if !self.own_rules_work(project_id) {
            return String::new();
        }
        let lines: Vec<String> = self
            .read()
            .iter()
            .filter(|r| applies(r, project_id) && effective_tier(r) == "prompt")
            .filter(|r| !is_builtin(r) || sets::has_level(text(r, "id"), "prompt"))
            .map(|r| format!("- **{}.** {}", text(r, "title"), to_say(text(r, "message"))))
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        format!("{}{}", texts::PROMPT_BLOCK, lines.join("\n"))
    }

    /// The accepted rules against one call.
    pub fn evaluate(&self, ctx: &RuleCtx, spoken: &mut Spoken) -> RuleResult {
        let mut result = RuleResult::default();
        if !self.own_rules_work(ctx.project_id) {
            return result;
        }
        for rule in self.read().iter().filter(|r| applies(r, ctx.project_id)) {
            if is_builtin(rule) {
                continue;
            }
            let Some(trigger) = trigger_of(rule) else {
                continue;
            };
            let tier = effective_tier(rule);
            // What works in the prompt or in the project's file stops nothing.
            if matches!(tier, "prompt" | "file") || !trigger_matches(trigger, ctx) {
                continue;
            }
            let id = text(rule, "id").to_string();
            let said = Said {
                rule_id: id.clone(),
                message: to_say(text(rule, "message")),
                written: rule.get("form").is_some_and(Value::is_object)
                    || rule["provenance"]["findingId"] == "manual",
                skills: trigger
                    .get("requireSkillThisSession")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            };
            if tier == "deny" && !ctx.measure {
                let n = spoken.denies.entry(id.clone()).or_insert(0);
                if *n >= PRACTICE_RULE_MAX_DENIES && !always_stops(rule) {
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

    /// Count a fire or a bypass on the rule's row, and for the project it
    /// happened in. Best effort.
    pub fn note(&self, project: &str, rule_id: &str, kind: Note) {
        self.note_working(project, rule_id, kind);
        let _ = self.update(|rules| {
            let Some(metrics) = rules
                .iter_mut()
                .find(|r| text(r, "id") == rule_id)
                .and_then(|r| r.get_mut("metrics"))
                .and_then(Value::as_object_mut)
            else {
                return (false, false);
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
            (true, true)
        });
    }
}
