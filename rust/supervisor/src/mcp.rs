//! The in-process server `marvin-supervise`. The listing is the original's,
//! byte for byte; the handlers are the verbs.

use std::sync::Arc;

use marvin_base::{js, json};
use marvin_claude::{McpServer, Tool, ToolResult};
use serde_json::Value;

use crate::verbs::Verbs;

pub const SERVER_NAME: &str = "marvin-supervise";

/// `SUPERVISE_TOOL_NAMES` with each tool's description and input schema.
const LISTING: &str = include_str!("supervise_tools.json");

/// What the input schema asks, for the keywords the listing uses.
pub fn invalid(schema: &Value, value: &Value, at: &str) -> Option<String> {
    let fail = |why: &str| {
        Some(format!(
            "{}: {why}",
            if at.is_empty() { "input" } else { at }
        ))
    };
    if let Some(any) = schema["anyOf"].as_array() {
        return if any.iter().any(|s| invalid(s, value, at).is_none()) {
            None
        } else {
            fail("does not match any allowed type")
        };
    }
    if let Some(all) = schema["enum"].as_array()
        && !all.contains(value)
    {
        return fail("is not one of the allowed values");
    }
    let count = |key: &str| schema[key].as_u64().and_then(|n| usize::try_from(n).ok());
    match schema["type"].as_str() {
        Some("string") => {
            let Some(text) = value.as_str() else {
                return fail("must be a string");
            };
            let units = js::len(text);
            if count("minLength").is_some_and(|n| units < n) {
                return fail("is too short");
            }
            if count("maxLength").is_some_and(|n| units > n) {
                return fail("is too long");
            }
        }
        Some("boolean") => {
            if !value.is_boolean() {
                return fail("must be a boolean");
            }
        }
        Some("number" | "integer") => {
            let Some(n) = value.as_f64() else {
                return fail("must be a number");
            };
            if schema["type"] == "integer" && n.fract() != 0.0 {
                return fail("must be a whole number");
            }
            if schema["minimum"].as_f64().is_some_and(|m| n < m)
                || schema["exclusiveMinimum"].as_f64().is_some_and(|m| n <= m)
            {
                return fail("is too small");
            }
            if schema["maximum"].as_f64().is_some_and(|m| n > m) {
                return fail("is too large");
            }
        }
        Some("array") => {
            let Some(all) = value.as_array() else {
                return fail("must be an array");
            };
            if count("minItems").is_some_and(|n| all.len() < n) {
                return fail("has too few items");
            }
            if count("maxItems").is_some_and(|n| all.len() > n) {
                return fail("has too many items");
            }
            if schema["items"].is_object() {
                for (i, one) in all.iter().enumerate() {
                    if let Some(why) = invalid(&schema["items"], one, &format!("{at}[{i}]")) {
                        return Some(why);
                    }
                }
            }
        }
        Some("object") => {
            let Some(map) = value.as_object() else {
                return fail("must be an object");
            };
            for key in schema["required"].as_array().into_iter().flatten() {
                if key.as_str().is_some_and(|k| !map.contains_key(k)) {
                    return Some(format!("{}: is required", key.as_str().unwrap_or_default()));
                }
            }
            for (key, one) in map {
                let of = schema["properties"]
                    .get(key)
                    .or_else(|| Some(&schema["additionalProperties"]).filter(|s| s.is_object()));
                if let Some(of) = of
                    && let Some(why) = invalid(of, one, key)
                {
                    return Some(why);
                }
            }
        }
        _ => {}
    }
    None
}

/// The keys a schema does not name are dropped, as the original's validator
/// drops them.
fn stripped(schema: &Value, value: &Value) -> Value {
    match (value, schema["properties"].as_object()) {
        (Value::Object(map), Some(properties)) => map
            .iter()
            .filter_map(|(key, v)| Some((key.clone(), stripped(properties.get(key)?, v))))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        (Value::Array(all), None) => all.iter().map(|v| stripped(&schema["items"], v)).collect(),
        _ => value.clone(),
    }
}

/// What the verbs get of a call's arguments, or why they do not fit the tool.
pub fn arguments(name: &str, args: &Value) -> Result<Value, String> {
    let listed = json::parse(LISTING).unwrap_or_default();
    let found = listed
        .as_array()
        .and_then(|all| all.iter().find(|entry| entry["name"] == name));
    let Some(schema) = found.map(|entry| &entry["inputSchema"]) else {
        return Ok(args.clone());
    };
    match invalid(schema, args, "") {
        Some(why) => Err(format!(
            "Input validation error: Invalid arguments for tool {name}: {why}"
        )),
        None => Ok(stripped(schema, args)),
    }
}

/// The verbs as the CLI calls them.
pub fn server(verbs: Arc<Verbs>) -> McpServer {
    let listed = json::parse(LISTING).unwrap_or_default();
    let tools = listed
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry["name"].as_str()?.to_string();
            let description = entry["description"].as_str()?.to_string();
            let input = entry["inputSchema"].clone();
            let (verbs, called) = (verbs.clone(), name.clone());
            Some(Tool::new(name, description, input, move |args| {
                let (verbs, called) = (verbs.clone(), called.clone());
                async move {
                    Ok(match arguments(&called, &args) {
                        Err(why) => ToolResult::error(why),
                        Ok(args) => ToolResult::text(verbs.call(&called, &args).await),
                    })
                }
            }))
        })
        .collect();
    let mut server = McpServer::new(SERVER_NAME, "1.0.0", tools);
    // The supervisor's gate admits no ToolSearch: a deferred tool set would
    // leave it unable to act at all.
    server.always_load = true;
    server
}
