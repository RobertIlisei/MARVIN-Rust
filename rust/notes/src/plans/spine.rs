//! `plan-spine.ts`: a `TodoWrite` batch moves the status of top-level steps,
//! joined by the `[N]` tag and by nothing else.

use std::sync::LazyLock;

use marvin_base::{js, json};
use regex::Regex;
use serde_json::{Map, Value};

/// A `[N]`, `[N-M]` or `[N.M]` prefix.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanTag {
    /// First and last step addressed, from 1. Numbers as JavaScript reads them.
    pub lo: f64,
    pub hi: f64,
    /// Sub-task key of `[N.M]`; a range never has one.
    pub sub: Option<String>,
    pub text: String,
}

static TAG: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^{ws}*\[([0-9]+)(?:{ws}*[-\x{{2013}}]{ws}*([0-9]+))?(?:\.([0-9A-Za-z][0-9A-Za-z.]*))?\]{ws}*({dot}*)$",
        ws = js::WS,
        dot = js::DOT
    ))
    .ok()
});

/// The highest step number a tag may name; a range is bounded with it. Above
/// it the row is plain text (`MAX_PLAN_STEP` of the original).
pub const MAX_PLAN_STEP: f64 = 1000.0;

pub fn parse_plan_tag(content: &str) -> Option<PlanTag> {
    let m = TAG.as_ref()?.captures(content)?;
    let lo = js::number(m.get(1)?.as_str());
    let hi = m.get(2).map_or(lo, |h| js::number(h.as_str()));
    let sub = m.get(3).map(|s| s.as_str().to_string());
    if lo > MAX_PLAN_STEP || hi > MAX_PLAN_STEP || hi < lo || (sub.is_some() && hi != lo) {
        return None;
    }
    let text = js::trim(m.get(4).map_or("", |t| t.as_str()));
    Some(PlanTag {
        lo,
        hi,
        sub,
        text: if text.is_empty() { content } else { text }.to_string(),
    })
}

struct Tagged<'a> {
    lo: f64,
    hi: f64,
    status: &'a str,
}

fn top_level_tagged(todos: &Value) -> Vec<Tagged<'_>> {
    todos
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|raw| {
            let tag = parse_plan_tag(raw.get("content")?.as_str()?)?;
            tag.sub.is_none().then(|| Tagged {
                lo: tag.lo,
                hi: tag.hi,
                status: raw
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("pending"),
            })
        })
        .collect()
}

/// The ordinals of the rows. A tag is bounded by `MAX_PLAN_STEP`.
fn ordinals<'a>(tagged: impl Iterator<Item = &'a Tagged<'a>>) -> Vec<f64> {
    let mut out = Vec::new();
    for t in tagged {
        let mut s = t.lo;
        while s <= t.hi {
            out.push(s);
            s += 1.0;
        }
    }
    out
}

/// The ordinals a batch marks completed, once each, in order.
pub fn steps_closed_by_batch(todos: &Value) -> Vec<f64> {
    let tagged = top_level_tagged(todos);
    let mut out = ordinals(tagged.iter().filter(|t| t.status == "completed"));
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

pub const REBASE_MIN_BATCH: usize = 3;

/// Tags exactly `1..K` for a `K` that is not the plan's step count: the model
/// renumbered a different list.
pub fn looks_rebased(tagged_steps: &[f64], step_count: usize) -> bool {
    if tagged_steps.len() < REBASE_MIN_BATCH || step_count == 0 {
        return false;
    }
    let mut sorted = tagged_steps.to_vec();
    sorted.sort_by(f64::total_cmp);
    if sorted.iter().enumerate().any(|(i, s)| *s != (i + 1) as f64) {
        return false;
    }
    tagged_steps.len() != step_count
}

#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The spine to store; the input when nothing was applied.
    pub state: Value,
    /// The batch was tagged, trusted and addressed to a live plan.
    pub joined: bool,
    pub changed: bool,
    pub tagged_rows: usize,
    pub total_rows: usize,
    pub distrusted: bool,
}

/// Apply a batch to the active plan. Anything unexpected leaves it unchanged.
pub fn apply_todos_to_spine(state: &Value, todos: &Value, at: &str) -> Applied {
    let unchanged = |distrusted: bool, tagged_rows: usize, total_rows: usize| Applied {
        state: state.clone(),
        joined: false,
        changed: false,
        tagged_rows,
        total_rows,
        distrusted,
    };
    let Some(plans) = state
        .get("plans")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty())
    else {
        return unchanged(false, 0, 0);
    };
    let total = todos.as_array().map_or(0, Vec::len);
    let tagged = top_level_tagged(todos);
    if tagged.is_empty() {
        return unchanged(false, 0, total);
    }
    let null = Value::Null;
    let active = state
        .get("activePlanId")
        .filter(|v| v.is_string())
        .unwrap_or(&null);
    let found = plans
        .iter()
        .position(|p| json::strict_eq(p.get("id"), Some(active)));
    let Some(index) = found else {
        return unchanged(false, tagged.len(), total);
    };
    let Some(plan) = plans.get(index) else {
        return unchanged(false, tagged.len(), total);
    };
    let Some(steps) = plan
        .get("steps")
        .and_then(Value::as_array)
        .filter(|s| !s.is_empty())
    else {
        return unchanged(false, tagged.len(), total);
    };
    let addressed = ordinals(tagged.iter());
    if looks_rebased(&addressed, steps.len()) {
        return unchanged(true, tagged.len(), total);
    }

    let mut next: Vec<Value> = steps
        .iter()
        .map(|s| {
            if s.is_object() || s.is_array() {
                Value::Object(json::spread(s))
            } else {
                s.clone()
            }
        })
        .collect();
    let mut changed = false;
    for t in &tagged {
        let mut s = t.lo.max(1.0);
        while s <= t.hi && s <= next.len() as f64 {
            if let Some(Value::Object(step)) = next.get_mut(s as usize - 1)
                && step.get("status").and_then(Value::as_str) != Some(t.status)
            {
                step.insert("status".into(), t.status.into());
                changed = true;
            }
            s += 1.0;
        }
    }
    let mut new_plan: Map<String, Value> = json::spread(plan);
    new_plan.insert("steps".into(), Value::Array(next));
    let mut new_plans = plans.clone();
    if let Some(slot) = new_plans.get_mut(index) {
        *slot = Value::Object(new_plan);
    }
    let mut out = json::spread(state);
    out.insert("plans".into(), Value::Array(new_plans));
    // The mark a loading client compares its replayed batch against.
    out.insert("lastTodoAt".into(), at.into());
    Applied {
        state: Value::Object(out),
        joined: true,
        changed,
        tagged_rows: tagged.len(),
        total_rows: total,
        distrusted: false,
    }
}
