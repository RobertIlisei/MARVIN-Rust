//! Plan shape (`practice-extractors.ts`): the one trigger that reads a plan.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use marvin_base::js;
use marvin_graph::areas::{Areas, areas_of_title};
use regex::Regex;
use serde_json::Value;

/// A plan needs this many `[N]` steps before its shape is judged.
pub const PLAN_SHAPE_MIN_STEPS: usize = 3;
const MAX_PLAN_STEP: f64 = 1000.0;

fn constant(pattern: &str) -> Regex {
    // INFALLIBLE: constant patterns, each compiled by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

static STEP_TAG: LazyLock<Regex> = LazyLock::new(|| {
    constant(&format!(
        r"^{ws}*\[([0-9]+)(?:\.([0-9]+))?\]{ws}*({dot}*)$",
        ws = js::WS,
        dot = js::DOT
    ))
});

// All three run on ASCII-lowercased text: the original's `i` folds no more.
static E2E: LazyLock<Regex> = LazyLock::new(|| {
    constant(&format!(
        r"(?-u:\b)(?:end(?:{ws}|-)?to(?:{ws}|-)?end|e2e)(?-u:\b)",
        ws = js::WS
    ))
});
static E2E_TESTS: LazyLock<Regex> = LazyLock::new(|| {
    constant(&format!(
        r"^{ws}+(?:tests?|testing|suite|specs?|coverage)(?-u:\b)",
        ws = js::WS
    ))
});
static SLICE_STRONG: LazyLock<Regex> = LazyLock::new(|| {
    let sep = format!("(?:{}|-)", js::WS);
    constant(&format!(
        r"(?-u:\b)tracer(?:{sep}bullets?)?(?-u:\b)|(?-u:\b)(?:thin|vertical|first|one){sep}slices?(?-u:\b)|(?-u:\b)walking{sep}skeleton(?-u:\b)|(?-u:\b)full{sep}stack(?-u:\b)"
    ))
});
static SLICE_WEAK: LazyLock<Regex> = LazyLock::new(|| {
    constant(&format!(
        r"(?-u:\b)slices?(?-u:\b)|(?-u:\b)(?:wire|wires|wired|hook|hooks|hooked|connect|connects|connected|plumb)(?-u:\b)(?:{ws}+up)?[^.;]*(?-u:\b)to(?-u:\b)|(?-u:\b)round(?:{ws}|-)trip(?-u:\b)",
        ws = js::WS
    ))
});
static PROCESS_STEP: LazyLock<Regex> = LazyLock::new(|| {
    constant(&format!(
        r"^{ws}*(?:\[[0-9.]+\]{ws}*)?(?:[^0-9A-Za-z_]*{ws}*)?(?:verify|verification|validate|test|tests|testing|qa|lint|typecheck|ship|commit|release|deploy|deployment|docs?|document|documentation|adr|review|pr-review|security-audit|graphify|backlog|wrap(?:{ws}|-)?up|cleanup|clean(?:{ws}|-)up)(?-u:\b)",
        ws = js::WS
    ))
});

/// Top-level `[N]` step titles of a `TodoWrite` payload, sorted by N, the first
/// title per N kept, sub-tasks and untagged items dropped.
pub fn plan_steps_of(todos: &Value) -> Vec<String> {
    let mut by_n: BTreeMap<u64, String> = BTreeMap::new();
    for item in todos.as_array().map(Vec::as_slice).unwrap_or_default() {
        let content = item.get("content").and_then(Value::as_str);
        let text = match content {
            Some(c) if !js::trim(c).is_empty() => c,
            _ => item.get("activeForm").and_then(Value::as_str).unwrap_or(""),
        };
        let Some(m) = STEP_TAG.captures(text) else {
            continue;
        };
        if m.get(2).is_some() {
            continue;
        }
        let n = js::number(&m[1]);
        if n > MAX_PLAN_STEP {
            continue;
        }
        let title = js::collapse_ws(m.get(3).map_or("", |t| t.as_str()));
        by_n.entry(n as u64)
            .or_insert_with(|| js::trim(&title).to_string());
    }
    by_n.into_values().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Horizontal,
    Vertical,
    SingleLayer,
    Unknown,
}

impl Shape {
    pub fn as_str(self) -> &'static str {
        match self {
            Shape::Horizontal => "horizontal",
            Shape::Vertical => "vertical",
            Shape::SingleLayer => "single-layer",
            Shape::Unknown => "unknown",
        }
    }
}

fn marked_as_slice(lower: &str) -> bool {
    let e2e = E2E.find_iter(lower).any(|m| {
        lower
            .get(m.end()..)
            .is_some_and(|rest| !E2E_TESTS.is_match(rest))
    });
    e2e || SLICE_STRONG.is_match(lower)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanShape {
    pub shape: Shape,
    /// Areas each step touches, in step order.
    pub layers_per_step: Vec<Vec<String>>,
    /// Distinct areas of the plan, by first appearance.
    pub layers: Vec<String>,
    /// 1-based: the first step that crosses areas or is marked as a slice.
    pub first_cross_step: Option<usize>,
}

/// With no areas (no graph, or fewer than two) every plan is `unknown`.
pub fn classify_plan(steps: &[String], areas: Option<&Areas>) -> PlanShape {
    let mut plan = PlanShape {
        shape: Shape::Unknown,
        layers_per_step: vec![Vec::new(); steps.len()],
        layers: Vec::new(),
        first_cross_step: None,
    };
    let Some(areas) = areas.filter(|a| a.areas.len() >= 2) else {
        return plan;
    };
    for (i, (title, here)) in steps.iter().zip(&mut plan.layers_per_step).enumerate() {
        let lower = title.to_ascii_lowercase();
        if PROCESS_STEP.is_match(&lower) {
            continue;
        }
        *here = areas_of_title(areas, title, false);
        for layer in here.iter() {
            if !plan.layers.contains(layer) {
                plan.layers.push(layer.clone());
            }
        }
        if plan.first_cross_step.is_none()
            && (areas_of_title(areas, title, true).len() >= 2
                || marked_as_slice(&lower)
                || (!here.is_empty() && SLICE_WEAK.is_match(&lower)))
        {
            plan.first_cross_step = Some(i + 1);
        }
    }
    plan.shape = match plan.layers.len() {
        0 => Shape::Unknown,
        1 => Shape::SingleLayer,
        _ if plan.first_cross_step.is_some() => Shape::Vertical,
        _ if steps.len() >= PLAN_SHAPE_MIN_STEPS => Shape::Horizontal,
        _ => Shape::Unknown,
    };
    plan
}

pub fn classify_plan_shape(steps: &[String], areas: Option<&Areas>) -> Shape {
    classify_plan(steps, areas).shape
}
