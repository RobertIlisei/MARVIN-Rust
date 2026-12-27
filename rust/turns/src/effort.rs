//! `effort.ts`: the reasoning-effort ladder.

const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

pub fn resolve(selection: Option<&str>, model: &str) -> &'static str {
    let raw = selection.unwrap_or("high").to_lowercase();
    let mapped = match raw.as_str() {
        "fast" => "low",
        "thinking" => "high",
        other => other,
    };
    let level = LEVELS
        .iter()
        .find(|l| **l == mapped)
        .copied()
        .unwrap_or("high");
    let top = matches!(level, "xhigh" | "max");
    if top && !model.to_ascii_lowercase().contains("opus") {
        "high"
    } else {
        level
    }
}

/// What was asked for, never above the ceiling.
pub fn clamp(requested: Option<&str>, ceiling: Option<&str>, model: &str) -> &'static str {
    let cap = resolve(ceiling, model);
    let Some(requested) = requested else {
        return cap;
    };
    let want = resolve(Some(requested), model);
    let rank = |level| LEVELS.iter().position(|l| *l == level);
    if rank(want) < rank(cap) { want } else { cap }
}
