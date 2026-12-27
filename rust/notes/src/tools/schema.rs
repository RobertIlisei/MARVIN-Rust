//! The argument checks the MCP SDK makes with zod before a tool runs, with
//! zod's issue objects and the SDK's error text.

use marvin_base::{js, json};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// Lengths in code points, as zod counts them.
    Str {
        min: Option<u32>,
        max: Option<u32>,
    },
    Bool,
    Enum(&'static [&'static str]),
    /// A safe integer. `above` is a bound and whether it is itself allowed.
    Int {
        above: (i64, bool),
        max: Option<i64>,
    },
    /// An array of strings, each at least `each` long.
    Strings {
        each: Option<u32>,
        max: Option<u32>,
    },
    /// `union([int().min(0), string().min(1)])`.
    IntOrStr,
    /// A string matching a regular expression, named as zod prints it.
    Pattern {
        source: &'static str,
        matches: fn(&str) -> bool,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

pub const fn required(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        required: true,
    }
}

pub const fn optional(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        required: false,
    }
}

fn type_name(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn wrong_type(expected: &str, value: Option<&Value>, name: &str) -> Value {
    json!({
        "expected": expected,
        "code": "invalid_type",
        "path": [name],
        "message": format!("Invalid input: expected {expected}, received {}", type_name(value)),
    })
}

/// One length or size bound that was not met.
fn bound(origin: &str, too_big: bool, limit: i64, inclusive: bool, name: &str) -> Value {
    let (code, key, size, sign) = if too_big {
        ("too_big", "maximum", "big", "<")
    } else {
        ("too_small", "minimum", "small", ">")
    };
    let equal = if inclusive { "=" } else { "" };
    let message = match origin {
        "string" => format!("Too {size}: expected string to have {sign}{equal}{limit} characters"),
        "array" => format!("Too {size}: expected array to have {sign}{equal}{limit} items"),
        _ => format!("Too {size}: expected {origin} to be {sign}{equal}{limit}"),
    };
    let mut issue = Map::new();
    issue.insert("origin".into(), origin.into());
    issue.insert("code".into(), code.into());
    issue.insert(key.into(), limit.into());
    issue.insert("inclusive".into(), inclusive.into());
    issue.insert("path".into(), json!([name]));
    issue.insert("message".into(), message.into());
    Value::Object(issue)
}

fn safe_bound(too_big: bool, name: &str) -> Value {
    let limit: i64 = 9_007_199_254_740_991;
    let (code, key, limit, message) = if too_big {
        (
            "too_big",
            "maximum",
            limit,
            format!("Too big: expected int to be <={limit}"),
        )
    } else {
        (
            "too_small",
            "minimum",
            -limit,
            format!("Too small: expected int to be >=-{limit}"),
        )
    };
    let mut issue = Map::new();
    issue.insert("code".into(), code.into());
    issue.insert(key.into(), limit.into());
    issue.insert(
        "note".into(),
        "Integers must be within the safe integer range.".into(),
    );
    issue.insert("origin".into(), "int".into());
    issue.insert("inclusive".into(), true.into());
    issue.insert("path".into(), json!([name]));
    issue.insert("message".into(), message.into());
    Value::Object(issue)
}

/// zod runs a length check on anything that has a `length`.
fn length_checks(
    value: &Value,
    min: Option<u32>,
    max: Option<u32>,
    name: &str,
    out: &mut Vec<Value>,
) {
    let (length, origin) = match value {
        Value::String(s) => (s.chars().count() as f64, "string"),
        Value::Array(a) => (a.len() as f64, "array"),
        Value::Object(o) => {
            let Some(length) = o.get("length") else {
                return;
            };
            let length = match length {
                Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
                Value::String(s) => js::number(s),
                Value::Null => 0.0,
                Value::Bool(b) => f64::from(u8::from(*b)),
                _ => f64::NAN,
            };
            (length, "unknown")
        }
        _ => return,
    };
    // A NaN length meets neither bound.
    if let Some(min) = min
        && (length.is_nan() || length < f64::from(min))
    {
        out.push(bound(origin, false, i64::from(min), true, name));
    }
    if let Some(max) = max
        && (length.is_nan() || length > f64::from(max))
    {
        out.push(bound(origin, true, i64::from(max), true, name));
    }
}

fn check(field: &Field, value: Option<&Value>, out: &mut Vec<Value>) {
    let name = field.name;
    if value.is_none() && !field.required {
        return;
    }
    match field.kind {
        Kind::Str { min, max } => {
            if !matches!(value, Some(Value::String(_))) {
                out.push(wrong_type("string", value, name));
            }
            if let Some(value) = value {
                length_checks(value, min, max, name, out);
            }
        }
        Kind::Bool => {
            if !matches!(value, Some(Value::Bool(_))) {
                out.push(wrong_type("boolean", value, name));
            }
        }
        Kind::Enum(values) => {
            if value
                .and_then(Value::as_str)
                .is_none_or(|v| !values.contains(&v))
            {
                let shown: Vec<String> = values.iter().map(|v| format!("\"{v}\"")).collect();
                out.push(json!({
                    "code": "invalid_value",
                    "values": values,
                    "path": [name],
                    "message": format!("Invalid option: expected one of {}", shown.join("|")),
                }));
            }
        }
        Kind::Strings { each, max } => {
            let Some(Value::Array(items)) = value else {
                out.push(wrong_type("array", value, name));
                if let Some(value) = value {
                    length_checks(value, None, max, name, out);
                }
                return;
            };
            // Too long an array is refused before its elements are looked at.
            if max.is_some_and(|max| items.len() > max as usize) {
                length_checks(value.unwrap_or(&Value::Null), None, max, name, out);
                return;
            }
            for (at, item) in items.iter().enumerate() {
                let kind = Kind::Str {
                    min: each,
                    max: None,
                };
                let mut found = Vec::new();
                check(&required(name, kind), Some(item), &mut found);
                for mut issue in found {
                    issue["path"] = json!([name, at]);
                    out.push(issue);
                }
            }
        }
        Kind::IntOrStr => {
            let options = [
                Kind::Int {
                    above: (0, true),
                    max: None,
                },
                Kind::Str {
                    min: Some(1),
                    max: None,
                },
            ];
            let found = options.map(|kind| {
                let mut issues = Vec::new();
                check(&required(name, kind), value, &mut issues);
                issues
            });
            // The option of the right type answers for itself.
            let aborted =
                |issues: &Vec<Value>| issues.iter().any(|issue| issue["code"] == "invalid_type");
            if found.iter().any(Vec::is_empty) {
                return;
            }
            if let Some(issues) = found.iter().find(|issues| !aborted(issues)) {
                out.extend(issues.iter().cloned());
                return;
            }
            let errors: Vec<Vec<Value>> = found
                .into_iter()
                .map(|issues| {
                    issues
                        .into_iter()
                        .map(|mut issue| {
                            issue["path"] = json!([]);
                            issue
                        })
                        .collect()
                })
                .collect();
            out.push(json!({
                "code": "invalid_union",
                "errors": errors,
                "path": [name],
                "message": "Invalid input",
            }));
        }
        Kind::Pattern { source, matches } => match value.and_then(Value::as_str) {
            Some(text) if matches(text) => {}
            Some(_) => out.push(json!({
                "origin": "string",
                "code": "invalid_format",
                "format": "regex",
                "pattern": format!("/{source}/"),
                "path": [name],
                "message": format!("Invalid string: must match pattern /{source}/"),
            })),
            None => out.push(wrong_type("string", value, name)),
        },
        Kind::Int { above, max } => {
            let Some(n) = value.and_then(Value::as_f64) else {
                out.push(wrong_type("number", value, name));
                return;
            };
            if n.fract() != 0.0 {
                out.push(json!({
                    "expected": "int",
                    "format": "safeint",
                    "code": "invalid_type",
                    "path": [name],
                    "message": "Invalid input: expected int, received number",
                }));
                return;
            }
            if n.abs() > 9_007_199_254_740_991.0 {
                out.push(safe_bound(n > 0.0, name));
            }
            let (low, inclusive) = above;
            if n < low as f64 || (!inclusive && n == low as f64) {
                out.push(bound("number", false, low, inclusive, name));
            }
            if let Some(max) = max
                && n > max as f64
            {
                out.push(bound("number", true, max, true, name));
            }
        }
    }
}

/// The arguments as an object, or the text of the error the model gets.
pub fn validate<'a>(
    tool: &str,
    fields: &[Field],
    args: &'a Value,
) -> Result<&'a Map<String, Value>, String> {
    let prefix =
        format!("MCP error -32602: Input validation error: Invalid arguments for tool {tool}: ");
    let Some(object) = args.as_object() else {
        // The original fails the whole request before its schema is consulted.
        return Err(format!("{prefix}expected an object"));
    };
    let mut issues = Vec::new();
    for field in fields {
        check(field, object.get(field.name), &mut issues);
    }
    if issues.is_empty() {
        Ok(object)
    } else {
        Err(format!(
            "{prefix}{}",
            json::stringify_pretty(&Value::Array(issues))
        ))
    }
}
