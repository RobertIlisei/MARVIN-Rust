//! `slash-commands.ts`. The original also keeps each catalogue in memory;
//! here the file is read every time, which the original writes together with
//! its memory.

use std::path::{Path, PathBuf};

use marvin_base::{js, json};
use serde_json::{Value, json};

use crate::tables::NATIVE_COMMANDS;
use crate::{Ctx, njoin, skills};

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
}

impl Command {
    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "description": self.description, "argumentHint": self.argument_hint })
    }
}

const MAX_COMMANDS: usize = 500;

fn by_name(a: &Command, b: &Command) -> std::cmp::Ordering {
    js::locale_compare(&a.name, &b.name)
}

/// `normaliseCommands`.
pub fn normalise(raw: &Value) -> Vec<Command> {
    let mut out: Vec<Command> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in raw.as_array().into_iter().flatten() {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let name = js::trim(name.strip_prefix('/').unwrap_or(name)).to_string();
        if name.is_empty() || !seen.insert(name.clone()) {
            continue;
        }
        let text = |k: &str| {
            item.get(k)
                .and_then(Value::as_str)
                .map(js::trim)
                .unwrap_or_default()
                .to_string()
        };
        out.push(Command {
            name,
            description: text("description"),
            argument_hint: text("argumentHint"),
        });
        if out.len() >= MAX_COMMANDS {
            break;
        }
    }
    out.sort_by(by_name);
    out
}

/// Nothing for an id that cannot be a folder name: it comes from a request.
pub fn catalog_path(ctx: &Ctx, project_id: &str) -> Option<PathBuf> {
    marvin_base::paths::is_safe_project_dir(project_id).then(|| {
        njoin(
            ctx.data_dir,
            &["sessions", project_id, "slash-commands.json"],
        )
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Catalog {
    pub commands: Vec<Command>,
    /// Empty when the file has no usable date.
    pub captured_at: String,
}

/// `saveSlashCommands`: nothing for an empty list, errors ignored.
pub fn save(ctx: &Ctx, project_id: &str, raw: &Value, now: &str) {
    let commands = normalise(raw);
    if commands.is_empty() {
        return;
    }
    let catalog = json!({
        "commands": commands.iter().map(Command::to_json).collect::<Vec<_>>(),
        "capturedAt": now,
    });
    let Some(path) = catalog_path(ctx, project_id) else {
        return;
    };
    if let Some(dir) = path.parent()
        && crate::mkdirs(dir).is_ok()
    {
        let _ = crate::write_file(&path, json::stringify(&catalog));
    }
}

pub fn read(ctx: &Ctx, project_id: &str) -> Option<Catalog> {
    let parsed = crate::read_json(&catalog_path(ctx, project_id)?)?;
    let commands = normalise(parsed.get("commands")?);
    if commands.is_empty() {
        return None;
    }
    let captured_at = parsed
        .get("capturedAt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some(Catalog {
        commands,
        captured_at,
    })
}

/// `expandNativeCommand`.
pub fn expand_native(text: &str) -> Option<String> {
    let rest = js::trim(text).strip_prefix('/')?;
    let mut words = rest.split(js::is_ws);
    let head = words.next().filter(|h| !h.is_empty())?.to_lowercase();
    let command = NATIVE_COMMANDS.iter().find(|c| c.0 == head)?;
    let args = words
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let args = js::trim(&args);
    Some(if args.is_empty() {
        command.3.to_string()
    } else {
        format!("{}\n\nAdditional instruction: {args}", command.3)
    })
}

/// The commands the skills on disk stand for.
pub fn filesystem_catalog(ctx: &Ctx, work_dir: &Path) -> Vec<Command> {
    let Ok(index) = skills::build_index(ctx, work_dir) else {
        return Vec::new();
    };
    let raw: Vec<Value> = index
        .user_global
        .iter()
        .chain(&index.project_local)
        .filter(|s| !s.name.is_empty())
        .map(|s| json!({ "name": s.name, "description": s.description }))
        .collect();
    normalise(&Value::Array(raw))
}

/// Captured wins over the folder, the native commands over both.
pub fn merge(captured: &[Command], filesystem: &[Command]) -> Vec<Command> {
    let mut out: Vec<Command> = Vec::new();
    let mut at = std::collections::HashMap::new();
    let native = NATIVE_COMMANDS.iter().map(|c| Command {
        name: c.0.into(),
        description: c.1.into(),
        argument_hint: c.2.into(),
    });
    for command in filesystem.iter().chain(captured).cloned().chain(native) {
        match at.get(&command.name) {
            Some(&i) => out[i] = command,
            None => {
                at.insert(command.name.clone(), out.len());
                out.push(command);
            }
        }
    }
    out.sort_by(by_name);
    out
}

pub fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let needle: Vec<u16> = needle.encode_utf16().collect();
    let mut i = 0;
    for c in haystack.chars() {
        // A JavaScript character never equals half of a pair.
        if needle.get(i) == Some(&(c as u32 as u16)) && c.len_utf16() == 1 {
            i += 1;
        }
        if i == needle.len() {
            return true;
        }
    }
    needle.is_empty()
}

/// How well a command matches; lower is better.
pub fn rank(command: &Command, q: &str) -> Option<u8> {
    let name = command.name.to_lowercase();
    if name == q {
        return Some(0);
    }
    if name.starts_with(q) {
        return Some(1);
    }
    let segments: Vec<&str> = name.split('-').filter(|s| !s.is_empty()).collect();
    if segments.iter().any(|s| s.starts_with(q)) {
        return Some(2);
    }
    if name.contains(q) {
        return Some(3);
    }
    let initials: String = segments.iter().filter_map(|s| s.chars().next()).collect();
    if initials.starts_with(q) {
        return Some(4);
    }
    if is_subsequence(q, &name.replace('-', "")) {
        return Some(5);
    }
    command.description.to_lowercase().contains(q).then_some(6)
}

pub fn filter(commands: &[Command], query: &str, limit: usize) -> Vec<Command> {
    let q = js::trim(query).to_lowercase();
    if q.is_empty() {
        return commands.iter().take(limit).cloned().collect();
    }
    let mut scored: Vec<(u8, &Command)> = commands
        .iter()
        .filter_map(|c| Some((rank(c, &q)?, c)))
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| by_name(a.1, b.1)));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, c)| c.clone())
        .collect()
}
