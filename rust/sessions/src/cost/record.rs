//! The writes of the ledger: the turn engine's calls.

use marvin_base::paths::DataDir;
use marvin_base::{js, json};
use serde_json::{Map, Value, json};

use super::{
    CostFile, SIGNALS, account_signals, cumulative_delta, entries, inherited, non_neg, object_mut,
    to_number,
};
use crate::transcript::Unreadable;

/// The five counters of one model, as the SDK names them.
const CUMULATIVE: [&str; 5] = [
    "costUSD",
    "inputTokens",
    "outputTokens",
    "cacheReadInputTokens",
    "cacheCreationInputTokens",
];
/// The same as an entry names them.
const PER_TURN: [&str; 5] = [
    "costUsd",
    "inputTokens",
    "outputTokens",
    "cacheReadTokens",
    "cacheCreationTokens",
];

fn present<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|v| !v.is_null())
}

fn number_or_absent(value: Option<&Value>) -> Result<Option<f64>, Unreadable> {
    match value {
        None => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(_) => Err(Unreadable::Unsupported),
    }
}

fn set_if(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        map.insert(key.into(), value);
    }
}

impl CostFile {
    /// Books one turn. `input` is the original's `RecordTurnInput`; `id` and
    /// `at_ms` are the entry's. Nothing when the turn reported nothing.
    pub fn record_turn_cost(
        &self,
        data: &DataDir,
        input: &Value,
        id: &str,
        at_ms: i64,
    ) -> Result<Option<Value>, Unreadable> {
        let sdk = input.get("sdk").cloned().unwrap_or_default();
        if present(input, "costUsd").is_none()
            && !json::truthy(input.get("tokenUsage"))
            && present(&sdk, "totalCostUsd").is_none()
        {
            return Ok(None);
        }
        self.change(data, |file| {
            let entry = turn_entry(file, input, &sdk, id, at_ms)?;
            match object_mut(file).get_mut("entries") {
                Some(Value::Array(list)) => list.push(entry.clone()),
                _ => return Err(Unreadable::Unsupported),
            }
            Ok((true, Some(entry)))
        })
    }

    pub fn record_open_router_balance(
        &self,
        data: &DataDir,
        total_credits: &Value,
        total_usage: &Value,
        at_ms: i64,
    ) -> Result<(), Unreadable> {
        self.change(data, |file| {
            object_mut(file).insert(
                "openRouter".into(),
                json!({"totalCredits": total_credits, "totalUsage": total_usage, "fetchedAt": js::iso(at_ms)}),
            );
            Ok((true, ()))
        })
    }

    /// The latest account signals of a project; nothing when unchanged.
    pub fn record_account_info(
        &self,
        data: &DataDir,
        project_id: &str,
        info: &Value,
        at_ms: i64,
    ) -> Result<(), Unreadable> {
        let signals = account_signals(info);
        if signals.is_empty() {
            return Ok(());
        }
        if inherited(project_id) {
            return Err(Unreadable::Unsupported);
        }
        self.change(data, |file| {
            let previous = file.get("accounts").and_then(|a| a.get(project_id));
            if let Some(previous) = previous.filter(|p| json::truthy(Some(p)))
                && SIGNALS
                    .iter()
                    .all(|k| json::strict_eq(previous.get(*k), signals.get(*k)))
            {
                return Ok((false, ()));
            }
            let mut row = signals.clone();
            row.insert("at".into(), js::iso(at_ms).into());
            let file = object_mut(file);
            let mut accounts = json::spread(file.get("accounts").unwrap_or(&Value::Null));
            accounts.insert(project_id.into(), Value::Object(row));
            file.insert("accounts".into(), Value::Object(accounts));
            Ok((true, ()))
        })
    }

    pub fn record_open_router_key_usage(
        &self,
        data: &DataDir,
        usage: &Map<String, Value>,
        at_ms: i64,
    ) -> Result<(), Unreadable> {
        self.change(data, |file| {
            let mut row = usage.clone();
            row.insert("fetchedAt".into(), js::iso(at_ms).into());
            object_mut(file).insert("openRouterKey".into(), Value::Object(row));
            Ok((true, ()))
        })
    }

    /// What `pollOpenRouterBalance` files of the two answers it fetched.
    pub fn apply_open_router_poll(
        &self,
        data: &DataDir,
        credits: Option<&Value>,
        key: Option<&Value>,
        at_ms: i64,
    ) -> Result<(), Unreadable> {
        if let Some(d) = credits.and_then(|c| c.get("data"))
            && let (Some(total), Some(usage)) = (d.get("total_credits"), d.get("total_usage"))
        {
            self.record_open_router_balance(data, total, usage, at_ms)?;
        }
        let Some(d) = key.and_then(|k| k.get("data")) else {
            return Ok(());
        };
        let finite = |k: &str| d.get(k).filter(|v| v.is_number()).cloned();
        let Some(usage) = finite("usage") else {
            return Ok(());
        };
        let mut row = Map::new();
        row.insert("usage".into(), usage);
        set_if(&mut row, "usageDaily", finite("usage_daily"));
        set_if(&mut row, "usageWeekly", finite("usage_weekly"));
        set_if(&mut row, "usageMonthly", finite("usage_monthly"));
        let remaining = d.get("limit_remaining").filter(|v| v.is_null()).cloned();
        set_if(
            &mut row,
            "limitRemaining",
            remaining.or_else(|| finite("limit_remaining")),
        );
        self.record_open_router_key_usage(data, &row, at_ms)
    }

    /// Records a `rate_limit_event`; answers the window it was about.
    pub fn record_claude_rate_limit(
        &self,
        data: &DataDir,
        info: &Value,
        at_ms: i64,
    ) -> Result<Value, Unreadable> {
        let status = info.get("status").and_then(Value::as_str);
        let Some(status @ ("allowed" | "allowed_warning" | "rejected")) = status else {
            return Ok(Value::Null);
        };
        let kind = match present(info, "rateLimitType") {
            None => "unknown".to_string(),
            Some(Value::String(s)) if !inherited(s) => s.clone(),
            Some(_) => return Err(Unreadable::Unsupported),
        };
        let unified = json::spread(info.get("unifiedWindows").unwrap_or(&Value::Null));
        let at = Value::from(js::iso(at_ms));
        self.change(data, |file| {
            let existing = match present(file, "claudeRateLimits") {
                None => Map::new(),
                Some(Value::Object(map)) => map.clone(),
                Some(_) => return Err(Unreadable::Unsupported),
            };
            let mut next = existing.clone();
            let mut headline = None;
            if kind != "unknown" || existing.is_empty() {
                let number = |k: &str| info.get(k).filter(|v| v.is_number()).cloned();
                // A gauge a little old is better than none.
                let carried = next
                    .get(&kind)
                    .and_then(|w| w.get("utilization"))
                    .filter(|v| v.is_number())
                    .cloned();
                let mut window = Map::new();
                window.insert("type".into(), kind.clone().into());
                window.insert("status".into(), status.into());
                set_if(
                    &mut window,
                    "utilization",
                    number("utilization").or(carried),
                );
                set_if(&mut window, "resetsAt", number("resetsAt"));
                let text = |k: &str| info.get(k).filter(|v| v.is_string()).cloned();
                set_if(&mut window, "overageStatus", text("overageStatus"));
                let using = info.get("isUsingOverage").filter(|v| v.is_boolean());
                set_if(&mut window, "isUsingOverage", using.cloned());
                window.insert("at".into(), at.clone());
                headline = Some(Value::Object(window.clone()));
                next.insert(kind.clone(), Value::Object(window));
            }
            // Every window the event sized; its utilisation is the one shown.
            let mut sized = Vec::new();
            for (wtype, w) in &unified {
                if !(w.is_object() || w.is_array()) {
                    continue;
                }
                if inherited(wtype) {
                    return Err(Unreadable::Unsupported);
                }
                sized.push(Value::from(wtype.clone()));
                let mut window = match next.get(wtype).filter(|v| !v.is_null()) {
                    Some(base) => json::spread(base),
                    None => {
                        let mut base = Map::new();
                        base.insert("type".into(), wtype.clone().into());
                        base.insert("status".into(), "allowed".into());
                        base.insert("at".into(), at.clone());
                        base
                    }
                };
                if *wtype == kind {
                    window.insert("status".into(), status.into());
                }
                for key in ["utilization", "resetsAt"] {
                    set_if(
                        &mut window,
                        key,
                        w.get(key).filter(|v| v.is_number()).cloned(),
                    );
                }
                window.insert("at".into(), at.clone());
                next.insert(wtype.clone(), Value::Object(window));
            }
            if headline.is_none() && unified.is_empty() {
                return Ok((false, Value::Null));
            }
            let answer = headline.unwrap_or_else(|| {
                unified
                    .keys()
                    .next()
                    .and_then(|first| next.get(first))
                    .cloned()
                    .unwrap_or_default()
            });
            let file = object_mut(file);
            file.insert("claudeRateLimits".into(), Value::Object(next));
            if !sized.is_empty() {
                file.insert(
                    "claudeRateLimitsLatestSet".into(),
                    json!({"types": sized, "at": at}),
                );
            }
            Ok((true, answer))
        })
    }
}

/// Narrows an SDK message to a rate-limit payload.
pub fn rate_limit_payload(event: &Value) -> Option<&Value> {
    (event.get("type").and_then(Value::as_str) == Some("rate_limit_event"))
        .then(|| event.get("rate_limit_info"))?
        .filter(|info| info.is_object() || info.is_array())
}

/// The newest entry of an SDK session that carries cumulative totals.
fn baseline_for<'a>(entries: &'a [Value], sdk_session: &Value) -> Option<&'a Value> {
    entries.iter().rev().find(|e| {
        json::strict_eq(e.get("sdkSessionId"), Some(sdk_session))
            && json::truthy(e.get("sdkCumulative"))
    })
}

struct Turn {
    usd: f64,
    models: Vec<Value>,
    cumulative: Value,
    starts_chain_mid_session: bool,
}

/// This turn's SDK figures from the cumulative totals. A zero total is never a
/// baseline: crash results carry zeroes.
fn from_cumulative(
    file: &Value,
    input: &Value,
    sdk: &Value,
    sdk_session: Option<&Value>,
) -> Result<Option<Turn>, Unreadable> {
    let Some(total) = sdk
        .get("totalCostUsd")
        .filter(|v| v.is_number())
        .and_then(Value::as_f64)
        .filter(|t| *t > 0.0)
    else {
        return Ok(None);
    };
    let usage = present(sdk, "modelUsage")
        .map(json::spread)
        .unwrap_or_default();
    let mut counters: Vec<(&String, [f64; 5])> = Vec::new();
    let mut cumulative = Map::new();
    for (model, u) in &usage {
        if !(u.is_object() || u.is_array()) {
            continue;
        }
        if inherited(model) {
            return Err(Unreadable::Unsupported);
        }
        let values = CUMULATIVE.map(|k| non_neg(to_number(u.get(k))));
        let row: Map<String, Value> = CUMULATIVE
            .iter()
            .zip(values)
            .map(|(k, v)| ((*k).to_string(), json!(v)))
            .collect();
        cumulative.insert(model.clone(), Value::Object(row));
        counters.push((model, values));
    }
    let base = sdk_session
        .filter(|s| json::truthy(Some(s)))
        .and_then(|s| baseline_for(entries(file), s));
    let session = input.get("marvinSessionId");
    let starts_chain_mid_session = base.is_none()
        && json::truthy(session)
        && entries(file).iter().any(|e| {
            e.get("v").and_then(Value::as_f64) != Some(2.0)
                && json::strict_eq(e.get("marvinSessionId"), session)
        });
    let base = base.and_then(|b| b.get("sdkCumulative"));
    let base_total = number_or_absent(base.and_then(|b| b.get("costUsd")))?;
    let base_models = base.and_then(|b| present(b, "models"));
    // A total that restarted voids every model's baseline too.
    let reset = base.is_some() && total < base_total.unwrap_or(0.0);
    // Integer-like names come first, as JavaScript lists them.
    counters.sort_by_key(|(model, _)| {
        model
            .parse::<u32>()
            .ok()
            .filter(|n| n.to_string() == **model)
            .map_or((1, 0), |n| (0, n))
    });
    let mut models = Vec::new();
    for (model, values) in counters {
        let before = base_models.filter(|_| !reset).and_then(|m| m.get(model));
        let mut row = Map::new();
        row.insert("model".into(), model.clone().into());
        let mut delta = [0.0; 5];
        for i in 0..5 {
            let was = number_or_absent(before.and_then(|b| b.get(CUMULATIVE[i])))?;
            delta[i] = cumulative_delta(values[i], was);
            row.insert(PER_TURN[i].into(), json!(delta[i]));
        }
        if let Some(basis) = usage
            .get(model)
            .and_then(|u| u.get("costBasis"))
            .filter(|b| b.is_string())
        {
            row.insert("costBasis".into(), basis.clone());
        }
        if delta[0] > 0.0 || delta[1..].iter().sum::<f64>() > 0.0 {
            models.push(Value::Object(row));
        }
    }
    Ok(Some(Turn {
        usd: cumulative_delta(total, base_total),
        models,
        cumulative: json!({"costUsd": non_neg(total), "models": cumulative}),
        starts_chain_mid_session,
    }))
}

fn turn_entry(
    file: &Value,
    input: &Value,
    sdk: &Value,
    id: &str,
    at_ms: i64,
) -> Result<Value, Unreadable> {
    let tokens = present(input, "tokenUsage").cloned().unwrap_or_default();
    let sdk_session = present(sdk, "sessionId");
    let turn = from_cumulative(file, input, sdk, sdk_session)?;
    let auth = input.get("authMode").and_then(Value::as_str);
    let mut kind = input.get("costKind").cloned();
    let number = |v: Option<&Value>| v.filter(|v| v.is_number()).and_then(Value::as_f64);

    // What the figure means depends on who pays.
    let cost = if let Some(known) = number(input.get("costUsd")) {
        non_neg(known)
    } else if turn.as_ref().is_some_and(|t| t.starts_chain_mid_session) {
        kind = Some("unknown".into());
        0.0
    } else if auth == Some("openrouter") {
        let estimate = number(input.get("estimateUsd"));
        kind = Some(
            if estimate.is_some() {
                "estimate"
            } else {
                "unknown"
            }
            .into(),
        );
        estimate.map_or(0.0, non_neg)
    } else if let Some(turn) = &turn {
        let guessed = turn
            .models
            .iter()
            .any(|m| m.get("costBasis").and_then(Value::as_str) == Some("unknown"));
        kind = Some(
            match auth {
                Some("subscription") => "api-equivalent",
                Some("anthropic-api") if !guessed => "billed",
                _ => "estimate",
            }
            .into(),
        );
        turn.usd
    } else {
        kind = kind.filter(|k| !k.is_null()).or(Some("unknown".into()));
        0.0
    };

    let truthy = |key: &str| input.get(key).filter(|v| json::truthy(Some(v))).cloned();
    let count = |key: &str| present(&tokens, key).cloned().unwrap_or_else(|| 0.into());
    let writes = |key: &str| {
        tokens
            .get("cache_creation")
            .and_then(|c| c.get(key))
            .filter(|v| v.is_number())
            .cloned()
    };
    let mut entry = Map::new();
    entry.insert("id".into(), id.into());
    entry.insert("v".into(), 2.into());
    entry.insert("at".into(), js::iso(at_ms).into());
    set_if(&mut entry, "projectId", input.get("projectId").cloned());
    set_if(&mut entry, "marvinSessionId", truthy("marvinSessionId"));
    entry.insert("costUsd".into(), json!(cost));
    set_if(
        &mut entry,
        "costKind",
        kind.filter(|k| json::truthy(Some(k))),
    );
    let sdk_cost = turn.as_ref().map(|t| t.usd).filter(|usd| *usd != cost);
    set_if(&mut entry, "sdkCostUsd", sdk_cost.map(|usd| json!(usd)));
    entry.insert("inputTokens".into(), count("input_tokens"));
    entry.insert("outputTokens".into(), count("output_tokens"));
    entry.insert(
        "cacheCreationTokens".into(),
        count("cache_creation_input_tokens"),
    );
    entry.insert("cacheReadTokens".into(), count("cache_read_input_tokens"));
    set_if(
        &mut entry,
        "cacheWrite5mTokens",
        writes("ephemeral_5m_input_tokens"),
    );
    set_if(
        &mut entry,
        "cacheWrite1hTokens",
        writes("ephemeral_1h_input_tokens"),
    );
    for key in ["model", "advisorModel", "authMode"] {
        set_if(&mut entry, key, truthy(key));
    }
    set_if(
        &mut entry,
        "sdkSessionId",
        sdk_session.filter(|s| json::truthy(Some(s))).cloned(),
    );
    if let Some(turn) = turn {
        if !turn.models.is_empty() {
            entry.insert("models".into(), Value::Array(turn.models));
        }
        entry.insert("sdkCumulative".into(), turn.cumulative);
    }
    Ok(Value::Object(entry))
}
