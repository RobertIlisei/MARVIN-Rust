//! `context-baseline.ts`: the fixed load a turn starts with.

use serde_json::{Map, Value, json};

pub const SUBTYPE: &str = "marvin.context.baseline";

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn by_size(rows: &mut [Value]) {
    rows.sort_by(|a, b| {
        let tokens = |v: &Value| v["tokens"].as_f64().unwrap_or(0.0);
        tokens(b).total_cmp(&tokens(a))
    });
}

fn pick(rows: &[Value], name: &str) -> Vec<Value> {
    let mut out: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut kept = Map::new();
            for key in [name, "tokens"] {
                if let Some(v) = row.get(key) {
                    kept.insert(key.into(), v.clone());
                }
            }
            kept.into()
        })
        .collect();
    by_size(&mut out);
    out
}

/// Nothing when the answer is not a usage record.
pub fn of(usage: &Value) -> Option<Value> {
    let total = usage["totalTokens"].as_f64()?;
    let max = usage["maxTokens"].as_f64()?;
    let used: Vec<Value> = usage["categories"]
        .as_array()?
        .iter()
        .filter(|c| c["kind"] == "used")
        .cloned()
        .collect();
    let mut servers: Map<String, Value> = Map::new();
    for tool in list(usage, "mcpTools") {
        if tool["isLoaded"] == false {
            continue;
        }
        let name = tool["serverName"].as_str().unwrap_or_default();
        let sum = servers.get(name).and_then(Value::as_i64).unwrap_or(0)
            + tool["tokens"].as_i64().unwrap_or(0);
        servers.insert(name.into(), sum.into());
    }
    let mut out = Map::new();
    if let Some(threshold) = usage.get("autoCompactThreshold") {
        out.insert("autoCompactThreshold".into(), threshold.clone());
    }
    out.insert(
        "memoryFiles".into(),
        pick(list(usage, "memoryFiles"), "path").into(),
    );
    out.insert(
        "systemPromptSections".into(),
        pick(list(usage, "systemPromptSections"), "name").into(),
    );
    let skills = usage.get("skills").filter(|s| s.is_object());
    out.insert(
        "skills".into(),
        skills.map_or(Value::Null, |s| {
            json!({"total": s["totalSkills"], "included": s["includedSkills"], "tokens": s["tokens"]})
        }),
    );
    let attachments = &usage["messageBreakdown"];
    out.insert(
        "attachments".into(),
        pick(list(attachments, "attachmentsByType"), "name").into(),
    );
    if let Some(model) = usage.get("model") {
        out.insert("model".into(), model.clone());
    }
    out.insert("totalTokens".into(), usage["totalTokens"].clone());
    out.insert("maxTokens".into(), usage["maxTokens"].clone());
    let share = if max > 0.0 { total / max } else { 0.0 };
    out.insert("share".into(), share.into());
    out.insert("used".into(), pick(&used, "name").into());
    out.insert("mcpServers".into(), servers.into());
    Some(out.into())
}
