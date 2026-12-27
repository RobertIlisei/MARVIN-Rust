//! `memory-mcp.ts`: durable facts, one small file each under
//! `.marvin/memory/`, listed in `.marvin/memory.md`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use marvin_base::keyed_lock::with_keyed_lock;
use marvin_base::{fsx, js};
use marvin_claude::{McpServer, ToolResult};
use regex::Regex;
use serde_json::Value;

use super::ToolSet;
use super::schema::{Field, Kind, optional, required, validate};

const INDEX_HEADER: &str = "# Project Memory Index";
const MAX_HOOK_CHARS: usize = 200;
const MAX_BODY_CHARS: usize = 2000;
const MIN_PRACTICE_BODY_CHARS: usize = 80;
const TYPES: &[&str] = &["user", "feedback", "project", "reference", "practice"];
const NAME: &str = "marvin-memory";
const LISTING: &str = include_str!("memory.json");

/// Matched against ASCII-lowercased text, as JavaScript's `i` flag reads it.
static BANNED: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (
            r"(?-u:\b)not committed(?-u:\b)|(?-u:\b)not pushed(?-u:\b)|(?-u:\b)committed/pushed(?-u:\b)".to_string(),
            "commit state lives in git",
        ),
        (
            r"(?-u:\b)vitest(?-u:\b)|(?-u:\b)tsc clean(?-u:\b)|(?-u:\b)eslint(?-u:\b)|(?-u:\b)[0-9]+/[0-9]+ (tests|passing)(?-u:\b)".to_string(),
            "test/verification status is ephemeral",
        ),
        (
            format!(
                r"(?-u:\b)landed(?-u:\b){dot}*(?-u:\b)adr-[0-9]+|(?-u:\b)as-built(?-u:\b)|(?-u:\b)revision history(?-u:\b)",
                dot = js::DOT
            ),
            "implementation/ADR detail belongs in the ADR + git",
        ),
    ]
    .into_iter()
    .filter_map(|(re, why)| Regex::new(&re).ok().map(|re| (re, why)))
    .collect()
});

fn line_value(name: &str) -> Option<Regex> {
    Regex::new(&format!(
        r"^{name}:{ws}*({dot}+)",
        ws = js::WS,
        dot = js::DOT
    ))
    .ok()
}
static NAME_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| line_value("name"));
static HOOK_LINE: LazyLock<Option<Regex>> = LazyLock::new(|| line_value("description"));

/// The first `^key:\s*(.+)$` with the `m` flag; `\s` may cross lines here.
fn first_value(re: &LazyLock<Option<Regex>>, content: &str) -> Option<String> {
    let re = re.as_ref()?;
    std::iter::once(0)
        .chain(
            content
                .char_indices()
                .filter(|(_, c)| js::is_line_terminator(*c))
                .map(|(i, c)| i + c.len_utf8()),
        )
        .find_map(|i| Some(js::trim(re.captures(&content[i..])?.get(1)?.as_str()).to_string()))
}

fn slugify(name: &str) -> String {
    let mut mapped = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            mapped.push(c);
        } else if !mapped.ends_with('-') {
            mapped.push('-');
        }
    }
    let trimmed = mapped.trim_matches('-');
    let short = trimmed[..trimmed.len().min(60)].trim_end_matches('-');
    if short.is_empty() {
        "fact".into()
    } else {
        short.to_string()
    }
}

fn memory_dir(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join("memory")
}

fn fact_files(dir: &Path) -> Option<Vec<String>> {
    let mut files = fsx::read_dir_names(dir).ok()?;
    files.retain(|f| f.ends_with(".md"));
    Some(files)
}

/// Rebuild `.marvin/memory.md` from the fact files. Returns how many.
pub fn rewrite_memory_index(work_dir: &Path) -> Result<usize, String> {
    // Parallel tabs remember at once: an older read must not be written last.
    with_keyed_lock(&lock_key("index", work_dir), || {
        rebuild_memory_index(work_dir)
    })
}

fn lock_key(kind: &str, work_dir: &Path) -> String {
    let dir: PathBuf = work_dir.components().collect();
    format!("memory:{kind}:{}", dir.display())
}

fn rebuild_memory_index(work_dir: &Path) -> Result<usize, String> {
    let dir = memory_dir(work_dir);
    let mut files = fact_files(&dir).unwrap_or_default();
    files.sort_by(|a, b| js::cmp_utf16(a, b));
    let lines: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let content = fsx::read_text(&dir.join(f)).ok()?;
            let slug = f.strip_suffix(".md")?;
            let name = first_value(&NAME_LINE, &content).unwrap_or_else(|| slug.to_string());
            let hook = first_value(&HOOK_LINE, &content).unwrap_or_default();
            let hook = if hook.is_empty() {
                hook
            } else {
                format!(" \u{2014} {hook}")
            };
            // A wikilink, so that a vault draws the edge.
            Some(format!("- [[memory/{slug}|{name}]]{hook}"))
        })
        .collect();
    let list = if lines.is_empty() {
        "_No facts recorded yet._".to_string()
    } else {
        lines.join("\n")
    };
    let body = format!(
        "{INDEX_HEADER}\n\n\
         One line per durable fact (invariants, gotchas, constraints, external \
         facts). Details live in `.marvin/memory/<slug>.md`. Per-turn activity, \
         decisions, and verification status do NOT belong here \u{2014} they live in ADRs, \
         git, and the changelog (ADR-0042).\n\n{list}\n"
    );
    let path = work_dir.join(".marvin").join("memory.md");
    fsx::write_atomic(&path, body)?;
    Ok(lines.len())
}

/// Why `remember` refuses, or nothing.
pub fn validate_remember_payload(
    hook: &str,
    body: Option<&str>,
    fact_type: Option<&str>,
) -> Option<String> {
    let collapsed = js::collapse_ws(hook);
    let hook = js::trim(&collapsed);
    if js::len(hook) > MAX_HOOK_CHARS {
        return Some(format!(
            "Hook is {} chars (max {MAX_HOOK_CHARS}). memory is a \
             one-line-per-fact index \u{2014} tighten it to the essential invariant/gotcha.",
            js::len(hook)
        ));
    }
    let body = js::trim(body.unwrap_or_default());
    if js::len(body) > MAX_BODY_CHARS {
        return Some(format!(
            "Body is {} chars (max {MAX_BODY_CHARS}). If it needs more, \
             it's probably a decision (\u{2192} ADR) or an implementation trail (\u{2192} git/changelog), \
             not a memory fact.",
            js::len(body)
        ));
    }
    if fact_type == Some("practice") && js::len(body) < MIN_PRACTICE_BODY_CHARS {
        return Some(format!(
            "Rejected \u{2014} a practice lesson must cite the evidence behind it \
             (body is {} chars, needs {MIN_PRACTICE_BODY_CHARS}). \
             Say what was tried, what happened, and what to do instead. \
             \"Prefer X over Y\" with nothing behind it is advice, not a lesson, \
             and unevidenced advice is how a memory store becomes noise (ADR-0101).",
            js::len(body)
        ));
    }
    let haystack = format!("{hook}\n{body}").to_ascii_lowercase();
    BANNED
        .iter()
        .find(|(re, _)| re.is_match(&haystack))
        .map(|(_, why)| {
            format!(
                "Rejected \u{2014} this reads like activity/status, not a durable fact ({why}). \
                 memory.md holds only what's NOT re-derivable from ADRs/git/changelog \
                 (ADR-0042). Record decisions in an ADR and status in git/changelog."
            )
        })
}

fn fields(tool: &str) -> Option<&'static [Field]> {
    const ANY: Kind = Kind::Str {
        min: None,
        max: None,
    };
    const SOME: Kind = Kind::Str {
        min: Some(1),
        max: None,
    };
    const REMEMBER: &[Field] = &[
        required("name", SOME),
        required("hook", SOME),
        optional("body", ANY),
        optional("type", Kind::Enum(TYPES)),
    ];
    const RECALL: &[Field] = &[
        required("query", SOME),
        optional(
            "limit",
            Kind::Int {
                above: (1, true),
                max: Some(50),
            },
        ),
    ];
    match tool {
        "remember" => Some(REMEMBER),
        "recall" => Some(RECALL),
        _ => None,
    }
}

/// The memory tools of one project.
pub struct MemoryTools {
    pub work_dir: PathBuf,
}

impl MemoryTools {
    fn remember(
        &self,
        name: &str,
        hook: &str,
        body: Option<&str>,
        kind: Option<&str>,
    ) -> ToolResult {
        if let Some(rejection) = validate_remember_payload(hook, body, kind) {
            return ToolResult::error(rejection);
        }
        let collapsed = js::collapse_ws(hook);
        let hook = js::trim(&collapsed);
        let body = js::trim(body.unwrap_or_default());
        let kind = kind.unwrap_or("project");
        let slug = slugify(name);
        let dir = memory_dir(&self.work_dir);
        let written = (|| {
            fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
            let flat = name.replace('\n', " ");
            let fact = format!(
                "---\nname: {}\ndescription: {hook}\ntype: {kind}\n---\n\n{}\n",
                js::trim(&flat),
                if body.is_empty() { hook } else { body },
            );
            let path = dir.join(format!("{slug}.md"));
            // One lock for "is it new" and the write, so only one caller saves it.
            let existed = with_keyed_lock(&lock_key("fact", &self.work_dir), || {
                let existed = path.exists();
                fsx::write_atomic(&path, fact).map(|()| existed)
            })?;
            Ok::<_, String>((existed, rewrite_memory_index(&self.work_dir)?))
        })();
        match written {
            Ok((existed, count)) => ToolResult::text(format!(
                "{} fact `{slug}` ({kind}). memory index now has {count} fact{}.",
                if existed { "Updated" } else { "Saved" },
                if count == 1 { "" } else { "s" }
            )),
            Err(e) => ToolResult::error(format!("Failed to write memory fact: {e}")),
        }
    }

    fn recall(&self, query: &str, limit: Option<f64>) -> ToolResult {
        let dir = memory_dir(&self.work_dir);
        let Some(files) = fact_files(&dir) else {
            return ToolResult::text("No project memory yet (.marvin/memory/ is empty).");
        };
        let lower = query.to_lowercase();
        let terms: Vec<&str> = lower.split(js::is_ws).filter(|t| !t.is_empty()).collect();
        let mut hits: Vec<(usize, String)> = files
            .iter()
            .filter_map(|f| {
                let content = fsx::read_text(&dir.join(f)).ok()?;
                let text = content.to_lowercase();
                let score = terms.iter().filter(|t| text.contains(**t)).count();
                if score == 0 {
                    return None;
                }
                let slug = f.strip_suffix(".md")?;
                let name = first_value(&NAME_LINE, &content).unwrap_or_else(|| slug.to_string());
                let hook = first_value(&HOOK_LINE, &content).unwrap_or_default();
                Some((
                    score,
                    format!("- {name} \u{2014} {hook}  (.marvin/memory/{slug}.md)"),
                ))
            })
            .collect();
        if hits.is_empty() {
            return ToolResult::text(format!("No memory facts match \"{query}\"."));
        }
        hits.sort_by_key(|a| std::cmp::Reverse(a.0));
        let lines: Vec<String> = hits
            .into_iter()
            .take(limit.map_or(10, |l| l as usize))
            .map(|(_, line)| line)
            .collect();
        ToolResult::text(format!(
            "Memory facts matching \"{query}\":\n{}",
            lines.join("\n")
        ))
    }
}

impl ToolSet for MemoryTools {
    fn call(&self, tool: &str, args: &Value) -> ToolResult {
        let Some(fields) = fields(tool) else {
            return ToolResult::error(format!("MCP error -32602: Tool {tool} not found"));
        };
        let args = match validate(tool, fields, args) {
            Ok(args) => args,
            Err(text) => return ToolResult::error(text),
        };
        let text = |key: &str| args.get(key).and_then(Value::as_str);
        match tool {
            "remember" => self.remember(
                text("name").unwrap_or_default(),
                text("hook").unwrap_or_default(),
                text("body"),
                text("type"),
            ),
            _ => self.recall(
                text("query").unwrap_or_default(),
                args.get("limit").and_then(Value::as_f64),
            ),
        }
    }
}

/// `marvin-memory`, for a project.
pub fn memory_server(work_dir: PathBuf) -> McpServer {
    super::server(NAME, LISTING, Arc::new(MemoryTools { work_dir }))
}
