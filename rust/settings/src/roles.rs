//! `role-models.ts`, `role-efforts.ts` and the parts of `effort.ts` they use.

use std::path::PathBuf;

use marvin_base::{js, json};
use serde_json::{Map, Value, json};

use crate::models::{self, ModelList};
use crate::{Ctx, entries, js_string};

/// `(role, label, description, default, anthropic only)`; the default is a
/// tier, `inherit` or `off`.
pub const ROLES: [(&str, &str, &str, &str, bool); 9] = [
    (
        "scout",
        "Scout",
        "read-only research subagent",
        "inherit",
        false,
    ),
    (
        "graphExtractor",
        "Graph extractor",
        "graphify semantic-pass subagent",
        "haiku",
        false,
    ),
    (
        "backgroundModel",
        "Background",
        "Claude Code's own small-model calls (the `haiku` alias)",
        "inherit",
        false,
    ),
    (
        "serverAdvisor",
        "Server advisor",
        "Claude's built-in advisor — sees the whole transcript; off by default",
        "off",
        true,
    ),
    (
        "commitMessage",
        "Commit messages",
        "drafts a commit message from the staged diff",
        "haiku",
        false,
    ),
    (
        "practiceDraft",
        "Practice drafts",
        "drafts a practice rule's message from aggregates",
        "sonnet",
        false,
    ),
    (
        "sessionAuditor",
        "Session auditor",
        "read-only audit of a session, reported to you",
        "sonnet",
        false,
    ),
    (
        "skillDiscoverer",
        "Skill discovery",
        "proposes project skills from the codebase",
        "sonnet",
        false,
    ),
    (
        "supervisor",
        "Supervisor",
        "watches delegated tabs and answers their questions within your limits (ADR-0127)",
        "sonnet",
        false,
    ),
];

fn role_default(name: &str) -> Option<&'static str> {
    ROLES.iter().find(|r| r.0 == name).map(|r| r.3)
}

pub fn is_role(name: &str) -> bool {
    role_default(name).is_some()
}

/// `^[A-Za-z0-9][A-Za-z0-9._:/@[\]-]{0,199}$`.
pub fn is_valid_model_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() <= 200
        && b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._:/@[]-".contains(c))
}

#[derive(Debug, PartialEq)]
pub enum Invalid {
    Errors(Vec<String>),
    /// The original throws on this input.
    Thrown,
}

/// The clean map, or why it was refused.
pub fn validate(input: &Value) -> Result<Map<String, Value>, Invalid> {
    let Value::Object(input) = input else {
        return Err(Invalid::Errors(vec!["roles must be an object".into()]));
    };
    let mut errors = Vec::new();
    let mut roles = Map::new();
    for (key, value) in entries(input) {
        let default = role_default(key);
        if default.is_none() {
            errors.push(format!("unknown role: {key}"));
            continue;
        }
        let value = match value {
            Value::Null => continue,
            Value::String(s) if s.is_empty() => continue,
            Value::String(s) => s,
            _ => {
                errors.push(format!("{key}: must be a string"));
                continue;
            }
        };
        if value == "off" {
            match default {
                Some("off") => {
                    roles.insert(key.clone(), "off".into());
                }
                _ => errors.push(format!("{key}: cannot be off")),
            }
            continue;
        }
        if !is_valid_model_id(value) {
            errors.push(format!("{key}: not a model id"));
            continue;
        }
        roles.insert(key.clone(), value.clone().into());
    }
    if errors.is_empty() {
        Ok(roles)
    } else {
        Err(Invalid::Errors(errors))
    }
}

pub fn models_path(ctx: &Ctx) -> PathBuf {
    ctx.data_file("role-models.json")
}

pub fn read_models(ctx: &Ctx) -> Map<String, Value> {
    let Some(parsed) = crate::read_json(&models_path(ctx)) else {
        return Map::new();
    };
    if parsed.is_null() {
        return Map::new();
    }
    let roles = match parsed.get("roles") {
        None | Some(Value::Null) => json!({}),
        Some(v) => v.clone(),
    };
    match validate(&roles) {
        Ok(clean) => clean,
        Err(Invalid::Thrown) => Map::new(),
        Err(Invalid::Errors(_)) => {
            let mut kept = Map::new();
            let spread = json::spread(&roles);
            for (key, value) in entries(&spread) {
                let mut one = Map::new();
                one.insert(key.clone(), value.clone());
                match validate(&Value::Object(one)) {
                    Ok(_) => {
                        kept.insert(key.clone(), value.clone());
                    }
                    Err(Invalid::Thrown) => return Map::new(),
                    Err(Invalid::Errors(_)) => {}
                }
            }
            validate(&Value::Object(kept)).unwrap_or_default()
        }
    }
}

/// Temporary file beside it, then a rename, as the original writes both maps.
fn write_map(path: PathBuf, field: &str, map: &Map<String, Value>) -> Result<(), String> {
    if let Some(dir) = path.parent()
        && !dir.exists()
    {
        crate::mkdirs(dir)?;
    }
    marvin_base::fsx::keep_unreadable(&path, |v| v[field].is_object());
    let mut tmp = path.clone().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = Map::new();
    file.insert("version".into(), 1.into());
    file.insert(field.into(), Value::Object(map.clone()));
    let text = format!("{}\n", json::stringify_pretty(&Value::Object(file)));
    crate::write_file(&tmp, text)?;
    std::fs::rename(&tmp, &path).map_err(|e| marvin_base::fsx::node_error(&e, "rename", &tmp))
}

pub fn write_models(ctx: &Ctx, roles: &Map<String, Value>) -> Result<(), String> {
    write_map(models_path(ctx), "roles", roles)
}

/// One role changed; `None` puts it back on its default. The model must have
/// passed `validate`.
pub fn set_model(ctx: &Ctx, role: &str, model: Option<&str>) -> Result<(), String> {
    let mut next = read_models(ctx);
    match model.filter(|m| !m.is_empty()) {
        Some(m) => {
            next.insert(role.into(), m.into());
        }
        None => {
            next.shift_remove(role);
        }
    }
    write_models(ctx, &next)
}

/// The model a role runs on: an id, `inherit`, or nothing.
pub fn resolve(
    ctx: &Ctx,
    role: &str,
    stored: &Map<String, Value>,
    catalogue: &mut Option<ModelList>,
) -> Option<String> {
    let spec = ROLES.iter().find(|r| r.0 == role)?;
    let provider = models::active_provider(ctx);
    if spec.4 && provider != "anthropic" {
        return None;
    }
    let choice = stored.get(role).map(|v| js_string(Some(v)));
    if choice.as_deref() == Some("off") {
        return None;
    }
    if let Some(choice) = choice.filter(|c| !c.is_empty()) {
        let list = catalogue.get_or_insert_with(|| models::list_models_cached(ctx));
        if !list.models.iter().any(|m| m.live) || list.models.iter().any(|m| m.id == choice) {
            return Some(choice);
        }
        models::telemetry(json!({
            "kind": "model.role.stale",
            "role": role,
            "provider": provider,
            "choice": choice,
            "at": js::now_iso(),
        }));
    }
    match spec.3 {
        "off" => None,
        "inherit" => Some("inherit".into()),
        tier => {
            let list = catalogue.get_or_insert_with(|| models::list_models_cached(ctx));
            let id = models::latest_for_tier(ctx, list, tier)?;
            Some(models::ensure_provider_model_id(&id, &[], provider))
        }
    }
}

/// What the UI shows for every role.
pub fn describe(ctx: &Ctx) -> Value {
    let stored = read_models(ctx);
    let mut catalogue = None;
    ROLES
        .iter()
        .map(|&(role, label, description, default, anthropic_only)| {
            let default = match default {
                "off" => json!({ "kind": "off" }),
                "inherit" => json!({ "kind": "inherit" }),
                tier => json!({ "kind": "tier", "tier": tier }),
            };
            json!({
                "role": role,
                "label": label,
                "description": description,
                "default": default,
                "anthropicOnly": anthropic_only,
                "choice": stored.get(role).cloned().unwrap_or(Value::Null),
                "resolved": resolve(ctx, role, &stored, &mut catalogue),
            })
        })
        .collect()
}

/// `roleTurnOverrides`: the env and the flag-layer settings of a turn.
pub fn turn_overrides(background: Option<&str>, advisor: Option<&str>) -> (Value, Value) {
    let real = |m: Option<&str>| {
        m.filter(|m| !m.is_empty() && *m != "inherit")
            .map(str::to_string)
    };
    let mut env = Map::new();
    if let Some(model) = real(background) {
        env.insert("ANTHROPIC_DEFAULT_HAIKU_MODEL".into(), model.clone().into());
        env.insert("ANTHROPIC_SMALL_FAST_MODEL".into(), model.into());
    }
    let advisor = real(advisor);
    if advisor.is_none() {
        env.insert("CLAUDE_CODE_DISABLE_ADVISOR_TOOL".into(), "1".into());
    }
    let settings = advisor.map_or_else(|| json!({}), |m| json!({ "advisorModel": m }));
    (Value::Object(env), settings)
}

pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
pub const EFFORT_ROLES: [&str; 1] = ["supervisor"];

pub fn is_effort_rung(v: &Value) -> bool {
    v.as_str().is_some_and(|s| EFFORT_LEVELS.contains(&s))
}

/// The rungs `model` can run.
pub fn effort_options(model: Option<&str>) -> Vec<&'static str> {
    let top = model.is_some_and(|m| m.to_lowercase().contains("opus"));
    EFFORT_LEVELS
        .into_iter()
        .filter(|l| top || !matches!(*l, "xhigh" | "max"))
        .collect()
}

pub fn efforts_path(ctx: &Ctx) -> PathBuf {
    ctx.data_file("role-efforts.json")
}

pub fn read_efforts(ctx: &Ctx) -> Map<String, Value> {
    let mut out = Map::new();
    let parsed = crate::read_json(&efforts_path(ctx));
    for role in EFFORT_ROLES {
        if let Some(v) = parsed
            .as_ref()
            .and_then(|p| p.get("efforts")?.get(role))
            .filter(|v| is_effort_rung(v))
        {
            out.insert(role.into(), v.clone());
        }
    }
    out
}

/// One role's effort; `None` is Default.
pub fn set_effort(ctx: &Ctx, role: &str, effort: Option<&str>) -> Result<(), String> {
    let mut next = read_efforts(ctx);
    match effort {
        Some(e) => {
            next.insert(role.into(), e.into());
        }
        None => {
            next.shift_remove(role);
        }
    }
    write_map(efforts_path(ctx), "efforts", &next)
}

/// `resolveRoleEffort`.
pub fn resolve_effort(ctx: &Ctx, role: &str, model: Option<&str>) -> Value {
    let choice = read_efforts(ctx)
        .get(role)
        .and_then(Value::as_str)
        .map(str::to_string);
    let options = effort_options(model);
    let fits = choice.as_deref().is_some_and(|c| options.contains(&c));
    json!({
        "choice": choice,
        "resolved": if fits { choice.clone() } else { None },
        "options": options,
        "fellBack": choice.is_some() && !fits,
    })
}
