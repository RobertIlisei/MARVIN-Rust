//! What `GET /api/cost` answers.

use std::cmp::Ordering;
use std::collections::HashMap;

use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use serde_json::{Map, Value, json};

use super::{CostFile, entries, inherited, stamp};
use crate::transcript::Unreadable;

/// The counters of a period, in the order the original names them.
const SUMS: [&str; 7] = [
    "costUsd",
    "inputTokens",
    "outputTokens",
    "cacheCreationTokens",
    "cacheReadTokens",
    "cacheWrite5mTokens",
    "cacheWrite1hTokens",
];

/// One entry, its fields checked.
struct Entry<'a> {
    sums: [f64; 7],
    at: &'a str,
    auth_mode: &'a str,
    model: Option<&'a str>,
    cost_kind: Option<&'a str>,
    models: &'a [Value],
}

/// `null` is what the original wrote for a sum that was not a number, and what
/// it then adds as zero.
fn number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Null) => Some(0.0),
        value => value.and_then(Value::as_f64),
    }
}

/// A string, or nothing where the original reads `?? fallback`.
fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !inherited(s))
}

fn read_entry(e: &Value) -> Option<Entry<'_>> {
    let mut sums = [0.0; 7];
    for (i, key) in SUMS.iter().enumerate() {
        sums[i] = match e.get(*key) {
            None if i >= 5 => 0.0,
            value => number(value)?,
        };
    }
    let models = e.get("models").and_then(Value::as_array);
    let models = models.map(Vec::as_slice).unwrap_or_default();
    Some(Entry {
        sums,
        at: stamp(e.get("at"))?,
        auth_mode: text(e.get("authMode")).unwrap_or("unknown"),
        model: text(e.get("model")),
        cost_kind: e.get("costKind").and_then(Value::as_str),
        models,
    })
}

#[derive(Default, Clone)]
struct Aggregate {
    sums: [f64; 7],
    turns: u64,
    estimated: u64,
    unpriced: u64,
}

impl Aggregate {
    fn fold(&mut self, e: &Entry) {
        for (sum, value) in self.sums.iter_mut().zip(e.sums) {
            *sum += value;
        }
        self.turns += 1;
        self.estimated += u64::from(e.cost_kind == Some("estimate"));
        self.unpriced += u64::from(e.cost_kind == Some("unknown"));
    }

    fn to_map(&self) -> Map<String, Value> {
        let mut map: Map<String, Value> = SUMS
            .iter()
            .zip(self.sums)
            .map(|(k, v)| ((*k).to_string(), json!(v)))
            .collect();
        map.insert("turns".into(), self.turns.into());
        map.insert("estimatedTurns".into(), self.estimated.into());
        map.insert("unpricedTurns".into(), self.unpriced.into());
        map
    }
}

#[derive(Default)]
struct Period {
    all: Aggregate,
    by_mode: Vec<(String, Aggregate)>,
}

impl Period {
    fn fold(&mut self, e: &Entry) {
        self.all.fold(e);
        let at = match self.by_mode.iter().position(|(k, _)| k == e.auth_mode) {
            Some(at) => at,
            None => {
                self.by_mode
                    .push((e.auth_mode.to_string(), Aggregate::default()));
                self.by_mode.len() - 1
            }
        };
        self.by_mode[at].1.fold(e);
    }

    fn to_json(&self) -> Value {
        let mut map = self.all.to_map();
        let by: Map<String, Value> = self
            .by_mode
            .iter()
            .map(|(k, a)| (k.clone(), Value::Object(a.to_map())))
            .collect();
        map.insert("byAuthMode".into(), Value::Object(by));
        Value::Object(map)
    }
}

struct ModelRow {
    auth_mode: String,
    model: String,
    cost: f64,
    turns: u64,
    /// input, output, cache read, cache creation
    tokens: [f64; 4],
    estimated: bool,
}

#[derive(Default)]
struct Rows {
    rows: Vec<ModelRow>,
    index: HashMap<(String, String), usize>,
}

impl Rows {
    fn add(&mut self, mode: &str, model: &str, cost: f64, tokens: [f64; 4], estimated: bool) {
        let at = *self
            .index
            .entry((mode.to_string(), model.to_string()))
            .or_insert_with(|| {
                self.rows.push(ModelRow {
                    auth_mode: mode.to_string(),
                    model: model.to_string(),
                    cost: 0.0,
                    turns: 0,
                    tokens: [0.0; 4],
                    estimated: false,
                });
                self.rows.len() - 1
            });
        let row = &mut self.rows[at];
        row.cost += cost;
        row.turns += 1;
        for (sum, value) in row.tokens.iter_mut().zip(tokens) {
            *sum += value;
        }
        row.estimated |= estimated;
    }

    /// An OpenRouter turn's per-model cost is the SDK's rate card, not the
    /// bill: the turn's cost goes to its own model.
    fn fold(&mut self, e: &Entry) {
        let estimated = matches!(e.cost_kind, Some("estimate" | "unknown"));
        if e.models.is_empty() {
            let [cost, input, output, creation, read, ..] = e.sums;
            self.add(
                e.auth_mode,
                e.model.unwrap_or("unknown model"),
                cost,
                [input, output, read, creation],
                estimated,
            );
            return;
        }
        let sdk_priced = e.auth_mode != "openrouter" && e.cost_kind != Some("unknown");
        for m in e.models {
            let Some(model) = text(m.get("model")) else {
                continue;
            };
            let cost = if sdk_priced {
                number(m.get("costUsd")).unwrap_or_default()
            } else if Some(model) == e.model {
                e.sums[0]
            } else {
                0.0
            };
            let mut tokens = [0.0; 4];
            for (i, key) in [
                "inputTokens",
                "outputTokens",
                "cacheReadTokens",
                "cacheCreationTokens",
            ]
            .iter()
            .enumerate()
            {
                tokens[i] = number(m.get(*key)).unwrap_or_default();
            }
            let unknown = m.get("costBasis").and_then(Value::as_str) == Some("unknown");
            self.add(e.auth_mode, model, cost, tokens, estimated || unknown);
        }
    }

    fn sorted(mut self) -> Vec<Value> {
        // Costliest first, then by name.
        self.rows.sort_by(|a, b| {
            b.cost
                .partial_cmp(&a.cost)
                .filter(|o| *o != Ordering::Equal)
                .unwrap_or_else(|| js::locale_compare(&a.model, &b.model))
        });
        self.rows
            .into_iter()
            .map(|r| {
                let [input, output, read, creation] = r.tokens;
                json!({
                    "authMode": r.auth_mode,
                    "model": r.model,
                    "costUsd": r.cost,
                    "turns": r.turns,
                    "inputTokens": input,
                    "outputTokens": output,
                    "cacheReadTokens": read,
                    "cacheCreationTokens": creation,
                    "estimated": r.estimated,
                })
            })
            .collect()
    }
}

/// Current session, weekly, then per-model weeklies.
fn window_rank(kind: &str) -> u8 {
    match kind {
        "five_hour" => 0,
        "seven_day" => 1,
        k if k.starts_with("seven_day") => 2,
        _ => 3,
    }
}

const NUMBER_WORDS: [(&str, u32); 13] = [
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("fourteen", 14),
];

/// A readable label for any window type the server sends.
pub fn window_label(kind: &str) -> String {
    match kind {
        "five_hour" => return "current session".into(),
        "seven_day" => return "current week (all models)".into(),
        "seven_day_overage_included" => return "current week (incl. overage)".into(),
        "overage" => return "overage".into(),
        _ => {}
    }
    let parts: Vec<&str> = kind.split('_').filter(|p| !p.is_empty()).collect();
    let count = parts.first().and_then(|first| {
        NUMBER_WORDS
            .iter()
            .chain(&[("thirty", 30)])
            .find(|(w, _)| w == first)
            .map(|(_, n)| f64::from(*n))
            .or_else(|| {
                first
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| js::number(first))
            })
    });
    let unit = parts.get(1).map(|u| u.strip_suffix('s').unwrap_or(u));
    if let (Some(count), Some(unit)) = (count, unit)
        && ["minute", "hour", "day", "week", "month"].contains(&unit)
    {
        let span = if count == 5.0 && unit == "hour" {
            "current session".into()
        } else if count == 7.0 && unit == "day" {
            "current week".into()
        } else {
            format!("{}-{unit} window", js::number_to_string(count))
        };
        let scope = parts[2..].join(" ");
        let mut chars = scope.chars();
        return match chars.next() {
            Some(first) => format!("{span} ({}{})", first.to_uppercase(), chars.as_str()),
            None => span,
        };
    }
    if parts.is_empty() {
        kind.to_string()
    } else {
        parts.join(" ")
    }
}

/// A window whose refill time passed and that was not reported since is over.
/// One absent from the newest sized report is kept, and marked.
pub fn visible_windows(
    windows: &[&Value],
    latest_types: Option<&[Value]>,
    now_ms: i64,
) -> Result<Vec<Value>, Unreadable> {
    let mut out: Vec<(u8, String, Value)> = Vec::new();
    for w in windows {
        let Value::Object(map) = w else {
            continue;
        };
        let Some(kind) = text(map.get("type")) else {
            continue;
        };
        if let Some(resets) = map.get("resetsAt").and_then(Value::as_f64) {
            let reset_ms = resets * 1000.0;
            if reset_ms <= now_ms as f64 {
                // With its `Z`, one instant whoever reads it.
                let at = map.get("at").and_then(Value::as_str);
                let seen = at.and_then(js::date_parse);
                if !seen.is_some_and(|seen| seen as f64 >= reset_ms) {
                    continue;
                }
            }
        }
        let mut view = map.clone();
        view.insert("label".into(), window_label(kind).into());
        let listed = latest_types.map(|types| types.iter().any(|t| t.as_str() == Some(kind)));
        view.insert(
            "inLatestReport".into(),
            listed.map_or(Value::Null, Value::from),
        );
        out.push((window_rank(kind), kind.to_string(), Value::Object(view)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| js::locale_compare(&a.1, &b.1)));
    Ok(out.into_iter().map(|(_, _, v)| v).collect())
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Filter<'a> {
    pub project_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
}

impl CostFile {
    /// Turns and cost of each session of a project, in one pass.
    pub fn session_totals(
        &self,
        data: &DataDir,
        project_id: &str,
    ) -> Result<Vec<(String, u64, f64)>, Unreadable> {
        let file = self.read(data)?;
        let mut out: Vec<(String, u64, f64)> = Vec::new();
        let mut index: HashMap<&str, usize> = HashMap::new();
        for e in entries(&file) {
            if e.get("projectId").and_then(Value::as_str) != Some(project_id) {
                continue;
            }
            let Some(session) = text(e.get("marvinSessionId")).filter(|s| !s.is_empty()) else {
                continue;
            };
            let cost = number(e.get("costUsd")).unwrap_or_default();
            let at = *index.entry(session).or_insert_with(|| {
                out.push((session.to_string(), 0, 0.0));
                out.len() - 1
            });
            out[at].1 += 1;
            out[at].2 += cost;
        }
        Ok(out)
    }

    /// Today is the UTC day; the week is the last seven times 24 hours.
    pub fn summarize(
        &self,
        data: &DataDir,
        filter: Filter,
        now_ms: i64,
    ) -> Result<Value, Unreadable> {
        let file = self.read(data)?;
        let wanted = |e: &Value, key: &str, want: Option<&str>| {
            want.filter(|w| !w.is_empty())
                .is_none_or(|w| e.get(key).and_then(Value::as_str) == Some(w))
        };
        let today_key = js::iso(now_ms).chars().take(10).collect::<String>();
        let week_cutoff = now_ms - 7 * 24 * 60 * 60 * 1000;
        let (mut today, mut week, mut lifetime) =
            (Period::default(), Period::default(), Period::default());
        let (mut models_today, mut models_week) = (Rows::default(), Rows::default());
        let (mut legacy_cost, mut legacy_turns) = (0.0, 0u64);
        let (mut from, mut to) = (String::new(), String::new());
        let mut skipped = 0u64;
        let mut days: Vec<(String, f64, u64)> = Vec::new();
        let mut day_index: HashMap<String, usize> = HashMap::new();

        for e in entries(&file) {
            if !e.is_object() {
                skipped += 1;
                continue;
            }
            if !(wanted(e, "projectId", filter.project_id)
                && wanted(e, "marvinSessionId", filter.session_id))
            {
                continue;
            }
            if e.get("v").and_then(Value::as_f64) != Some(2.0) {
                let (Some(cost), Some(at)) = (number(e.get("costUsd")), stamp(e.get("at"))) else {
                    skipped += 1;
                    continue;
                };
                legacy_cost += cost;
                legacy_turns += 1;
                if from.is_empty() || at < from.as_str() {
                    from = at.to_string();
                }
                if at > to.as_str() {
                    to = at.to_string();
                }
                continue;
            }
            let Some(entry) = read_entry(e) else {
                skipped += 1;
                continue;
            };
            lifetime.fold(&entry);
            let day = &entry.at[..10];
            if day == today_key {
                today.fold(&entry);
                models_today.fold(&entry);
            }
            if js::date_parse(entry.at).is_some_and(|at| at >= week_cutoff) {
                week.fold(&entry);
                models_week.fold(&entry);
            }
            let at = *day_index.entry(day.to_string()).or_insert_with(|| {
                days.push((day.to_string(), 0.0, 0));
                days.len() - 1
            });
            days[at].1 += entry.sums[0];
            days[at].2 += 1;
        }
        if skipped > 0 {
            let path = super::cost_path(data);
            eprintln!(
                "[cost] {}: {skipped} entries skipped, they cannot be read",
                path.display()
            );
        }
        days.sort_by(|a, b| a.0.cmp(&b.0));
        let daily: Vec<Value> = days
            .split_off(days.len().saturating_sub(12))
            .into_iter()
            .map(|(day, cost, turns)| json!({"day": day, "costUsd": cost, "turns": turns}))
            .collect();

        let or_null = |key: &str| file.get(key).cloned().unwrap_or_default();
        let account = match filter.project_id.filter(|p| !p.is_empty()) {
            Some(project) => file
                .get("accounts")
                .and_then(|a| a.get(project))
                .cloned()
                .unwrap_or_default(),
            None => Value::Null,
        };
        let windows = file.get("claudeRateLimits").and_then(Value::as_object);
        let windows: Vec<&Value> = windows.into_iter().flat_map(|m| m.values()).collect();
        let latest = match file.get("claudeRateLimitsLatestSet") {
            set if !json::truthy(set) => None,
            Some(set) => set
                .get("types")
                .and_then(Value::as_array)
                .map(Vec::as_slice),
            None => None,
        };
        let legacy = if legacy_turns > 0 {
            json!({"costUsd": legacy_cost, "turns": legacy_turns, "from": from, "to": to})
        } else {
            Value::Null
        };
        Ok(json!({
            "today": today.to_json(),
            "week": week.to_json(),
            "lifetime": lifetime.to_json(),
            "daily": daily,
            "byModel": {"today": models_today.sorted(), "week": models_week.sorted()},
            "legacy": legacy,
            "openRouter": or_null("openRouter"),
            "openRouterKey": or_null("openRouterKey"),
            "account": account,
            "claudeRateLimits": visible_windows(&windows, latest, now_ms)?,
        }))
    }
}

/// `pollOpenRouterBalance` has something to do: it calls out and writes.
pub fn open_router_poll_due(data: &DataDir) -> bool {
    let Ok(text) = marvin_base::fsx::read_text(&data.0.join("auth-config.json")) else {
        return false;
    };
    let Some(raw) = json::parse(&text) else {
        return false;
    };
    let has_key = raw
        .get("apiKey")
        .and_then(Value::as_str)
        .is_some_and(|k| !k.is_empty());
    matches!(
        raw.get("mode").and_then(Value::as_str),
        Some("cli" | "api-key")
    ) && raw.get("provider").and_then(Value::as_str) == Some("openrouter")
        && has_key
}
