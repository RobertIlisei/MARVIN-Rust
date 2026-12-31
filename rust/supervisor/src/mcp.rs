//! The in-process server `marvin-supervise`. The listing is the original's but
//! for the length of a text and what a mandate needs (ADR-0151): `approve_plan`,
//! and `grounds` on `propose_queue`. After it come the verbs only this engine
//! has.

use std::sync::Arc;

use marvin_base::{js, json};
use marvin_claude::{McpServer, Tool, ToolResult};
use serde_json::{Value, json};

use crate::verbs::Verbs;

pub const SERVER_NAME: &str = "marvin-supervise";

/// `SUPERVISE_TOOL_NAMES` with each tool's description and input schema.
const LISTING: &str = include_str!("supervise_tools.json");

/// How a first message names the skills of its work, so that the tab's own
/// check reads them (ADR-0138).
const BRIEF: &str = "The first message the tab gets. Skills the work needs stand in one line of their own, each installed name in backticks and nothing else in the line, such as\nSkills: `test-driven-development`, `pr-review`\nLeave the line out when no skill is needed, and do not repeat one that the template already names.";

fn template() -> Value {
    json!({"type": "string", "minLength": 1, "maxLength": 40,
        "description": "A template the user approved, by its name. Your text takes the place of its task."})
}

/// The original's verbs and those it does not have (RUST-016).
fn listing() -> Vec<Value> {
    let mut all = match json::parse(LISTING) {
        Some(Value::Array(all)) => all,
        _ => Vec::new(),
    };
    for tool in &mut all {
        if tool["name"] == "propose_queue" {
            tool["inputSchema"]["properties"]["entries"]["items"]["properties"]["brief"]["description"] =
                BRIEF.into();
            tool["inputSchema"]["properties"]["entries"]["items"]["properties"]["kind"] = json!({
                "type": "string", "minLength": 1, "maxLength": 40,
                "description": "The kind of work, only one the user has named a limit for."});
            tool["inputSchema"]["properties"]["entries"]["items"]["properties"]["template"] =
                template();
        }
        if tool["name"] == "new_session" {
            tool["inputSchema"]["properties"]["template"] = template();
            tool["inputSchema"]["properties"]["firstMessage"]["description"] = BRIEF.into();
        }
    }
    all.push(crate::verbs::notes::tool());
    all.extend(crate::verbs::pull::tools());
    all.push(crate::verbs::ask::tool());
    all.push(crate::verbs::command::tool());
    all.push(crate::verbs::investigate::tool());
    all.push(crate::verbs::look_up::tool());
    all
}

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
            if let Some(most) = count("maxLength").filter(|n| units > *n) {
                return fail(&format!(
                    "is too long: {units} characters, and the limit is {most}"
                ));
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
    let listed = listing();
    let found = listed.iter().find(|entry| entry["name"] == name);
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
    let tools = listing()
        .into_iter()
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The line as it stands in the tool texts is one the tab's check reads.
    #[test]
    fn a_brief_written_as_the_tools_say_names_its_skills() {
        let all = listing();
        let properties = |name: &str| {
            let tool = all.iter().find(|t| t["name"] == name).unwrap();
            tool["inputSchema"]["properties"].clone()
        };
        for text in [
            &properties("new_session")["firstMessage"],
            &properties("propose_queue")["entries"]["items"]["properties"]["brief"],
        ] {
            assert_eq!(text["type"], "string");
            let said = text["description"].as_str().unwrap();
            let read = marvin_runner::brief::parse(said).unwrap();
            assert_eq!(read.required, ["test-driven-development", "pr-review"]);
        }
    }
}
