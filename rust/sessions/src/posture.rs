//! `posture.ts`: the orders, the checks and the meta write of a posture change.
//! The live turn, the event feed and the supervisor's ledger are the caller's:
//! the change says what to tell them.

use std::collections::HashMap;

use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use serde_json::{Map, Value};

use crate::meta::{self, Meta};
use crate::transcript::Unreadable;

/// Narrowest first.
pub const STRATEGY_ORDER: [&str; 3] = ["gated", "auto", "full"];
pub const MODE_ORDER: [&str; 3] = ["ask", "plan", "agent"];
pub const EFFORT_ORDER: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// The settable fields, in the order a patch is read.
const PATCH_KEYS: [&str; 4] = ["model", "thinkingMode", "permissionStrategy", "mode"];
const TIER_ORDER: [&str; 3] = ["haiku", "sonnet", "opus"];

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Patch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_strategy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

impl Patch {
    pub fn get(&self, field: &str) -> Option<&str> {
        match field {
            "model" => self.model.as_deref(),
            "thinkingMode" => self.thinking_mode.as_deref(),
            "permissionStrategy" => self.permission_strategy.as_deref(),
            "mode" => self.mode.as_deref(),
            _ => None,
        }
    }

    fn entries(&self) -> impl Iterator<Item = (&'static str, &str)> {
        PATCH_KEYS.iter().filter_map(|k| Some((*k, self.get(k)?)))
    }
}

/// `/^[A-Za-z0-9][A-Za-z0-9._:/@[\]-]{0,199}$/`
pub fn is_valid_model_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=200).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._:/@[]-".contains(c))
}

pub fn validate_posture_patch(input: &Value) -> Result<Patch, String> {
    let Value::Object(raw) = input else {
        return Err("posture must be an object".into());
    };
    let mut unknown: Vec<&str> = raw
        .keys()
        .map(String::as_str)
        .filter(|k| !PATCH_KEYS.contains(k))
        .collect();
    // Integer-like names come first, as `Object.keys` lists them.
    unknown.sort_by_key(|k| {
        k.parse::<u32>()
            .ok()
            .filter(|n| n.to_string() == *k)
            .map_or((1, 0), |n| (0, n))
    });
    if !unknown.is_empty() {
        return Err(format!(
            "not a settable posture field: {} (settable: {})",
            unknown.join(", "),
            PATCH_KEYS.join(", ")
        ));
    }
    let listed = |key: &str, order: &[&str]| match raw.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .filter(|s| order.contains(s))
            .map(|s| Some(s.to_string()))
            .ok_or_else(|| format!("{key} must be one of {}", order.join(", "))),
    };
    let model = match raw.get("model") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .map(js::trim)
                .filter(|s| is_valid_model_id(s))
                .ok_or("model must be a model id")?
                .to_string(),
        ),
    };
    let patch = Patch {
        model,
        thinking_mode: listed("thinkingMode", &EFFORT_ORDER)?,
        permission_strategy: listed("permissionStrategy", &STRATEGY_ORDER)?,
        mode: listed("mode", &MODE_ORDER)?,
    };
    if patch == Patch::default() {
        return Err("set at least one of model, thinkingMode, permissionStrategy, mode".into());
    }
    Ok(patch)
}

/// What the catalogue knows of a model's cost.
#[derive(Debug, Clone, Default)]
pub struct ModelCost {
    pub tier: Option<String>,
    /// `pricing.prompt`, a number or its text.
    pub prompt: Option<Value>,
}

pub type ModelLookup<'a> = dyn Fn(&str) -> Option<ModelCost> + 'a;

/// A lookup over a list, the last entry of an id winning.
pub fn lookup_in(models: HashMap<String, ModelCost>) -> impl Fn(&str) -> Option<ModelCost> {
    move |id| models.get(id).cloned()
}

fn prompt_price(info: Option<&ModelCost>) -> Option<f64> {
    let n = match info?.prompt.as_ref()? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => js::number(s),
        _ => return None,
    };
    n.is_finite().then_some(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Narrow,
    Widen,
    Same,
}

fn index_of(order: &[&str], value: &str) -> Option<usize> {
    order.iter().position(|v| *v == value)
}

/// An unknown `from` of none is the widest.
fn by_order(order: &[&str], from: Option<&Value>, to: &str) -> Direction {
    // `indexOf`: -1 for what the order does not name.
    let at = |v: Option<&str>| v.and_then(|v| index_of(order, v)).map_or(-1, |i| i as i64);
    let a = match from {
        None => order.len() as i64 - 1,
        Some(v) => at(v.as_str()),
    };
    let Some(b) = index_of(order, to).map(|i| i as i64) else {
        return Direction::Widen;
    };
    match b {
        b if b == a => Direction::Same,
        b if b < a => Direction::Narrow,
        _ => Direction::Widen,
    }
}

fn model_direction(from: Option<&Value>, to: Option<&Value>, lookup: &ModelLookup) -> Direction {
    if json::strict_eq(from, to) {
        return Direction::Same;
    }
    let of = |v: Option<&Value>| v.and_then(Value::as_str).and_then(lookup);
    let (a, b) = (of(from), of(to));
    let (pa, pb) = (prompt_price(a.as_ref()), prompt_price(b.as_ref()));
    let narrow = |yes: bool| {
        if yes {
            Direction::Narrow
        } else {
            Direction::Widen
        }
    };
    if let (Some(pa), Some(pb)) = (pa, pb) {
        return narrow(pb <= pa);
    }
    let tier = |m: &Option<ModelCost>| {
        m.as_ref()
            .and_then(|m| m.tier.as_deref())
            .and_then(|t| index_of(&TIER_ORDER, t))
    };
    match (tier(&a), tier(&b), pa, pb) {
        (Some(ta), Some(tb), None, None) => narrow(tb <= ta),
        // Unpriced, or no common scale: never assumed cheaper.
        _ => Direction::Widen,
    }
}

fn present<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key)
}

/// Agent to Plan or Ask narrows. Between those two the next turn's model
/// decides: Plan runs the advisor, Ask the executor.
fn mode_direction(from: &Value, to: &str, lookup: &ModelLookup) -> Direction {
    let f = present(from, "mode").filter(|v| !v.is_null());
    let name = f.map_or(Some("agent"), Value::as_str);
    if name == Some(to) {
        return Direction::Same;
    }
    if name == Some("agent") || to == "agent" {
        let f = f.cloned().unwrap_or_else(|| "agent".into());
        return by_order(&MODE_ORDER, Some(&f), to);
    }
    let model = present(from, "model");
    let plan = present(from, "advisorModel")
        .filter(|v| !v.is_null())
        .or(model);
    if name == Some("plan") {
        model_direction(plan, model, lookup)
    } else {
        model_direction(model, plan, lookup)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldChange {
    pub field: &'static str,
    pub from: Option<Value>,
    pub to: String,
    pub direction: Direction,
}

impl FieldChange {
    /// `field from → to`, as the refusal and the ledger word it.
    pub fn text(&self) -> String {
        let from = match &self.from {
            None | Some(Value::Null) => "?".to_string(),
            Some(Value::String(s)) => s.clone(),
            Some(other) => json::stringify(other),
        };
        format!("{} {from} → {}", self.field, self.to)
    }
}

pub fn classify_posture_change(
    from: &Value,
    patch: &Patch,
    lookup: &ModelLookup,
) -> Vec<FieldChange> {
    let mut out = Vec::new();
    let of = |key: &str| present(from, key).cloned();
    let mut push = |field, from: Option<Value>, to: &str, direction| {
        out.push(FieldChange {
            field,
            from,
            to: to.to_string(),
            direction,
        });
    };
    if let Some(to) = &patch.permission_strategy {
        let was = of("permissionStrategy");
        let direction = by_order(&STRATEGY_ORDER, was.as_ref(), to);
        push("permissionStrategy", was, to, direction);
    }
    if let Some(to) = &patch.mode {
        let was = of("mode")
            .filter(|v| !v.is_null())
            .unwrap_or_else(|| "agent".into());
        push("mode", Some(was), to, mode_direction(from, to, lookup));
    }
    if let Some(to) = &patch.thinking_mode {
        let was = of("thinkingMode");
        let known = was
            .as_ref()
            .filter(|v| v.as_str().is_some_and(|s| EFFORT_ORDER.contains(&s)));
        let direction = by_order(&EFFORT_ORDER, known, to);
        push("thinkingMode", was, to, direction);
    }
    if let Some(to) = &patch.model {
        let was = of("model");
        let direction = model_direction(was.as_ref(), Some(&Value::from(to.as_str())), lookup);
        push("model", was, to, direction);
    }
    out
}

pub fn is_narrowing(from: &Value, patch: &Patch, lookup: &ModelLookup) -> bool {
    classify_posture_change(from, patch, lookup)
        .iter()
        .all(|c| c.direction != Direction::Widen)
}

/// The narrower of two, `a` unless `b` is earlier in the order. What the order
/// does not name is earlier than everything, as `indexOf` puts it.
fn narrower<'a>(order: &[&str], a: &'a str, b: Option<&'a str>) -> &'a str {
    let at = |v: &str| index_of(order, v).map_or(-1, |i| i as i64);
    match b {
        Some(b) if !b.is_empty() && at(b) < at(a) => b,
        _ => a,
    }
}

pub fn narrower_strategy<'a>(a: &'a str, b: Option<&'a str>) -> &'a str {
    narrower(&STRATEGY_ORDER, a, b)
}

pub fn narrower_mode<'a>(a: &'a str, b: Option<&'a str>) -> &'a str {
    narrower(&MODE_ORDER, a, b)
}

pub fn narrower_effort<'a>(a: &'a str, b: Option<&'a str>) -> &'a str {
    let Some(b) = b.filter(|b| !b.is_empty()) else {
        return a;
    };
    match (index_of(&EFFORT_ORDER, a), index_of(&EFFORT_ORDER, b)) {
        (_, None) => a,
        (Some(ia), Some(ib)) if ib >= ia => a,
        _ => b,
    }
}

/// What a narrowing changes in a live turn: its gate asks on every call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrowing {
    pub permission_strategy: Option<String>,
    pub mode: Option<String>,
}

#[derive(Debug, Default)]
pub struct LiveNarrowings(HashMap<String, Narrowing>);

impl LiveNarrowings {
    pub fn set(&mut self, turn_id: &str, patch: &Narrowing) {
        let now = self.0.entry(turn_id.to_string()).or_default();
        if let Some(b) = &patch.permission_strategy {
            now.permission_strategy = Some(match &now.permission_strategy {
                Some(a) => narrower_strategy(a, Some(b)).to_string(),
                None => b.clone(),
            });
        }
        if let Some(b) = &patch.mode {
            now.mode = Some(match &now.mode {
                Some(a) => narrower_mode(a, Some(b)).to_string(),
                None => b.clone(),
            });
        }
    }

    pub fn get(&self, turn_id: &str) -> Option<&Narrowing> {
        self.0.get(turn_id)
    }

    pub fn clear(&mut self, turn_id: &str) {
        self.0.remove(turn_id);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    User,
    Supervisor,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::User => "user",
            Actor::Supervisor => "supervisor",
        }
    }
}

/// The ledger line a supervisor's act asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerNote {
    /// `act` or `escalate`.
    pub decision: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Applied {
        meta: Box<Meta>,
        changes: Vec<FieldChange>,
        revision: Value,
        /// For a turn that is running: apply at once. A widening never is.
        live: Narrowing,
        ledger: Option<LedgerNote>,
    },
    Refused {
        status: u16,
        error: String,
        changes: Vec<FieldChange>,
        ledger: Option<LedgerNote>,
    },
}

fn count(meta: &Meta, key: &str) -> f64 {
    meta.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Changes a session's posture without a turn. Run under the session's lock;
/// the caller announces `session.posture` and sets the live narrowing.
pub fn apply_posture_change(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    patch: &Patch,
    actor: Actor,
    lookup: &ModelLookup,
    now_ms: i64,
) -> Result<Outcome, Unreadable> {
    meta::with_meta_lock(project_id, session_id, || {
        apply_held(data, project_id, session_id, patch, actor, lookup, now_ms)
    })
}

fn apply_held(
    data: &DataDir,
    project_id: &str,
    session_id: &str,
    patch: &Patch,
    actor: Actor,
    lookup: &ModelLookup,
    now_ms: i64,
) -> Result<Outcome, Unreadable> {
    let refused = |status, error: String| Outcome::Refused {
        status,
        error,
        changes: Vec::new(),
        ledger: None,
    };
    let Some(record) = meta::read_session_meta(data, project_id, session_id)? else {
        return Ok(refused(
            404,
            "no such session (posture can only change on a session that has started)".into(),
        ));
    };
    let posture = record.get("posture").cloned().unwrap_or_default();
    let changes = classify_posture_change(&posture, patch, lookup);
    let widening: Vec<String> = changes
        .iter()
        .filter(|c| c.direction == Direction::Widen)
        .map(FieldChange::text)
        .collect();
    let supervisor = actor == Actor::Supervisor;
    // Widening is the user's act.
    if !widening.is_empty() && supervisor {
        let what = widening.join("; ");
        return Ok(Outcome::Refused {
            status: 409,
            error: format!(
                "a supervisor may only narrow a posture; widening escalates to the user: {what}"
            ),
            changes,
            ledger: Some(LedgerNote {
                decision: "escalate",
                reason: format!("widening is the user's act (ADR-0127 §4): {what}"),
            }),
        });
    }

    let held = count(&record, "postureRevision");
    let revision = if held + 1.0 < 9e15 {
        Value::from((held + 1.0) as i64)
    } else {
        Value::from(held + 1.0)
    };
    // Fields the app has not seen yet keep their hold.
    let unseen = count(&record, "postureAck") < held;
    let mut over = match record.get("postureOverride") {
        Some(o) if unseen => json::spread(o),
        _ => Map::new(),
    };
    for (key, value) in patch.entries() {
        over.insert(key.into(), value.into());
    }
    // What the supervisor narrowed away, from the first narrowing of a field.
    // `None`: the field was not there, which still counts as kept.
    let mut before: Vec<(String, Option<Value>)> = record
        .get("postureBeforeSupervisor")
        .map(json::spread)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, Some(v)))
        .collect();
    for c in &changes {
        if c.direction == Direction::Same {
            continue;
        }
        let at = before.iter().position(|(k, _)| k == c.field);
        match (supervisor, at) {
            (true, None) => before.push((c.field.into(), posture.get(c.field).cloned())),
            (false, Some(at)) => {
                before.remove(at);
            }
            _ => {}
        }
    }
    if !supervisor {
        before.retain(|(k, _)| patch.get(k).is_none());
    }
    let before = (!before.is_empty()).then(|| {
        Value::Object(
            before
                .into_iter()
                .filter_map(|(k, v)| Some((k, v?)))
                .collect(),
        )
    });
    let mut next_posture = json::spread(&posture);
    for (key, value) in patch.entries() {
        next_posture.insert(key.into(), value.into());
    }
    let stored = [
        ("posture", Some(Value::Object(next_posture))),
        ("postureRevision", Some(revision.clone())),
        ("postureSource", Some(actor.as_str().into())),
        ("postureSetAt", Some(js::iso(now_ms).into())),
        ("postureOverride", Some(Value::Object(over))),
        ("postureBeforeSupervisor", before),
    ];
    let Some(next) = meta::update_held(data, project_id, session_id, &stored, now_ms)? else {
        return Ok(refused(400, "could not write the session meta".into()));
    };
    let narrowed = |field: &str| {
        changes
            .iter()
            .any(|c| c.field == field && c.direction == Direction::Narrow)
    };
    let live = Narrowing {
        permission_strategy: patch
            .permission_strategy
            .clone()
            .filter(|_| narrowed("permissionStrategy")),
        mode: patch.mode.clone().filter(|_| narrowed("mode")),
    };
    let ledger = supervisor.then(|| LedgerNote {
        decision: "act",
        reason: format!(
            "narrowed: {}",
            changes
                .iter()
                .map(FieldChange::text)
                .collect::<Vec<_>>()
                .join("; ")
        ),
    });
    Ok(Outcome::Applied {
        meta: Box::new(next),
        changes,
        revision,
        live,
        ledger,
    })
}

/// The API-set fields the chat route keeps over a client that has not echoed the
/// revision.
pub fn api_posture_hold(meta: Option<&Meta>, client_revision: Option<f64>) -> Option<Value> {
    let meta = meta?;
    let over = meta
        .get("postureOverride")
        .filter(|v| json::truthy(Some(v)))?;
    let revision = meta
        .get("postureRevision")
        .filter(|v| json::truthy(Some(v)))?;
    let held = revision.as_f64().unwrap_or(f64::NAN);
    if client_revision.unwrap_or(0.0) >= held {
        return None;
    }
    Some(Value::Object(json::spread(over)))
}

/// The revision a client may acknowledge: never past the one held.
pub fn ack_revision(meta: Option<&Meta>, client_revision: Option<f64>) -> Option<f64> {
    let held = meta.map_or(0.0, |m| count(m, "postureRevision"));
    client_revision.map(|c| c.min(held).max(0.0))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnPosture {
    pub model: String,
    pub permission_strategy: String,
    pub thinking_mode: String,
    pub mode: String,
}

/// A server-started or queued turn: the narrower of what armed it and what the
/// tab holds now. The model moves only to one known to cost no more.
pub fn scheduled_turn_posture(
    model: &str,
    permission_strategy: &str,
    thinking_mode: &str,
    mode: Option<&str>,
    tab: Option<&Value>,
    over: Option<&Value>,
    lookup: &ModelLookup,
) -> TurnPosture {
    let text = |v: Option<&Value>, key: &str| {
        v.and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let mut model = model.to_string();
    for candidate in [text(tab, "model"), text(over, "model")]
        .into_iter()
        .flatten()
    {
        let from = Value::from(model.as_str());
        let to = Value::from(candidate.as_str());
        if !candidate.is_empty()
            && model_direction(Some(&from), Some(&to), lookup) == Direction::Narrow
        {
            model = candidate;
        }
    }
    let strategy = text(tab, "permissionStrategy");
    let effort = text(tab, "thinkingMode");
    let tab_mode = text(tab, "mode");
    TurnPosture {
        model,
        permission_strategy: narrower_strategy(permission_strategy, strategy.as_deref()).into(),
        thinking_mode: narrower_effort(thinking_mode, effort.as_deref()).into(),
        mode: narrower_mode(mode.unwrap_or("agent"), tab_mode.as_deref()).into(),
    }
}
