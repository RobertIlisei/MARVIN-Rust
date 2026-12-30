//! ADR-0156 rule 4: a rule the user writes. The form is data; the trigger is
//! built here and never taken from the caller.

use marvin_base::{js, path_glob};
use serde_json::{Value, json};

use crate::text;

const TEXT_MAX: usize = 1200;
const SKILLS_MAX: usize = 10;
const COMMAND_MAX: usize = 200;
const COMMIT: &str = "\\bgit\\b[^|;&\\n]*\\bcommit\\b";

#[derive(Debug, Default, Clone)]
pub struct OwnRule {
    /// What the assistant is told.
    pub text: String,
    pub title: Option<String>,
    /// `{ on: always | edit | command | tool | commit, paths, command, pattern, tool }`
    pub when: Value,
    /// `{ skills }`: what lifts the rule.
    pub check: Value,
    /// `file`, `prompt`, `nudge` or `deny`; absent is the recommended one.
    pub tier: Option<String>,
    /// `always` or `twice`; absent is the strictest that can be met.
    pub brake: Option<String>,
    pub global: bool,
}

/// Words of a command as a pattern: any space between them, and not inside a
/// longer word.
fn command_pattern(words: &str) -> String {
    let words: Vec<String> = words
        .split(js::is_ws)
        .filter(|w| !w.is_empty())
        .map(regex::escape)
        .collect();
    format!(r"(?:^|[^\w-]){}(?:$|[^\w-])", words.join(r"\s+"))
}

/// A path pattern of the form against a whole path, from any folder down.
fn path_pattern(globs: &[String]) -> String {
    let one = |glob: &String| {
        let mut out = String::new();
        let mut rest = glob.trim_start_matches('/');
        while let Some(c) = rest.chars().next() {
            if let Some(after) = rest.strip_prefix("**/") {
                out.push_str("(?:.*/)?");
                rest = after;
            } else if let Some(after) = rest.strip_prefix("**") {
                out.push_str(".*");
                rest = after;
            } else {
                match c {
                    '*' => out.push_str("[^/]*"),
                    '?' => out.push_str("[^/]"),
                    c => out.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
                }
                rest = rest.get(c.len_utf8()..).unwrap_or_default();
            }
        }
        out
    };
    let all: Vec<String> = globs.iter().map(one).collect();
    format!("(?:^|/)(?:{})(?:/.*)?$", all.join("|"))
}

fn globs(when: &Value) -> Vec<String> {
    path_glob::sanitize_globs(&when["paths"])
}

/// The trigger of a form, or what is missing.
fn trigger(when: &Value, skills: &[String]) -> Result<Value, String> {
    let paths = globs(when);
    let word = |k: &str| js::trim(text(when, k));
    let mut out = match text(when, "on") {
        "always" => return Ok(Value::Null),
        "edit" if paths.is_empty() => {
            return Err("name at least one path, for example src/generated/**".into());
        }
        "edit" => json!({
            "tool": "^(Edit|Write)$", "field": "file_path", "pattern": path_pattern(&paths),
        }),
        "command" => {
            let pattern = match (word("command"), word("pattern")) {
                ("", "") => return Err("name the command, for example git push".into()),
                (_, given) if !given.is_empty() => {
                    marvin_practice::linear_pattern(given)?;
                    given.to_string()
                }
                (command, _) if js::len(command) > COMMAND_MAX => {
                    return Err(format!(
                        "the command is too long (at most {COMMAND_MAX} characters)"
                    ));
                }
                (command, _) => command_pattern(command),
            };
            json!({ "tool": "^Bash$", "field": "command", "pattern": pattern })
        }
        "tool" => {
            let tool = word("tool");
            let known = tool
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
            if tool.is_empty() || !known || tool.len() > 100 {
                return Err("name the tool, for example WebFetch".into());
            }
            json!({ "tool": format!("^{tool}$") })
        }
        "commit" => {
            let mut out = json!({ "tool": "^Bash$", "field": "command", "pattern": COMMIT });
            if !paths.is_empty() {
                out["paths"] = paths.into();
            }
            out
        }
        _ => {
            return Err(
                "say what to watch: the edit of a file, a command, a tool, a commit, or always"
                    .into(),
            );
        }
    };
    if !skills.is_empty() {
        out["requireSkillThisSession"] = skills.into();
    }
    Ok(out)
}

/// When the rule speaks, as a sentence.
pub fn when_text(form: &Value) -> String {
    let when = &form["when"];
    let paths = globs(when).join(", ");
    let at = match text(when, "on") {
        "edit" => format!("a file matching {paths} is edited"),
        "command" => match js::trim(text(when, "command")) {
            "" => format!("a command matches {}", js::trim(text(when, "pattern"))),
            command => format!("the command “{command}” is run"),
        },
        "tool" => format!("the tool {} is used", js::trim(text(when, "tool"))),
        "commit" if paths.is_empty() => "a commit is made".into(),
        "commit" => format!("a commit takes a file matching {paths}"),
        _ => return "In every turn.".into(),
    };
    let skills: Vec<&str> = form["check"]["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if skills.is_empty() {
        format!("When {at}.")
    } else {
        format!(
            "When {at} and {} has not run in this session.",
            skills.join(" or ")
        )
    }
}

/// A rule row without what the store adds, or why the form cannot be one.
pub fn build(spec: &OwnRule) -> Result<Value, String> {
    let message = js::slice_to(js::trim(&spec.text), TEXT_MAX);
    if message.is_empty() {
        return Err("write the rule as a sentence".into());
    }
    let mut skills: Vec<String> = Vec::new();
    for s in spec.check["skills"].as_array().into_iter().flatten() {
        let s = js::trim(s.as_str().unwrap_or_default());
        if !marvin_settings::brief::is_skill_name(s) {
            return Err(format!("“{s}” is not the name of a skill"));
        }
        if !skills.iter().any(|k| k == s) {
            skills.push(s.to_string());
        }
    }
    skills.truncate(SKILLS_MAX);
    let trigger = trigger(&spec.when, &skills)?;
    let watched = !trigger.is_null();
    let recommended = if watched { "deny" } else { "prompt" };
    let tier = spec.tier.as_deref().unwrap_or(recommended);
    if !watched && matches!(tier, "nudge" | "deny") {
        return Err("there is no moment to act at: say what to watch, or give it as advice".into());
    }
    if !["prompt", "nudge", "deny", "file"].contains(&tier) {
        return Err("choose where the rule works".into());
    }
    // A stop that nothing the engine sees can lift would hold a turn for ever.
    let brake = match spec.brake.as_deref() {
        Some("always") if skills.is_empty() => {
            return Err(
                "“always stop” needs a way to pass that MARVIN can see: name a skill that \
                 has to run first, or let it pass after two refusals"
                    .into(),
            );
        }
        Some("twice") => "twice",
        None if skills.is_empty() => "twice",
        _ => "always",
    };
    let title = spec.title.as_deref().map(js::trim).unwrap_or_default();
    let title = if title.is_empty() {
        message.lines().next().unwrap_or_default()
    } else {
        title
    };
    let form = json!({ "when": spec.when, "check": { "skills": skills } });
    Ok(json!({
        "title": js::slice_to(title, 200),
        "tier": tier,
        "brake": brake,
        "trigger": trigger,
        "message": message,
        "whenText": when_text(&form),
        "form": form,
    }))
}
