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

use crate::facts::{self, Fact, memory_dir};

use super::ToolSet;
use super::schema::{Field, Kind, optional, required, validate};

const INDEX_HEADER: &str = "# Project Memory Index";
const MAX_HOOK_CHARS: usize = 200;
const MAX_BODY_CHARS: usize = 2000;
const MIN_PRACTICE_BODY_CHARS: usize = 80;
/// Tried approaches a project holds: more would be a log.
const MAX_TRIED: usize = 40;
const MAX_HISTORY: usize = 5;
const TYPES: &[&str] = &[
    "user",
    "feedback",
    "project",
    "reference",
    "practice",
    "tried",
];
const OUTCOMES: &[&str] = &["worked", "did-not-work", "partly"];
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

/// The repository can ship a link where MARVIN writes. One that stays in the
/// project is followed.
fn stays(work_dir: &Path, path: &Path) -> Result<(), String> {
    if marvin_files::links::leaves_project(work_dir, path) {
        let shown = path.strip_prefix(work_dir).unwrap_or(path).display();
        return Err(format!(
            "`{shown}` goes through a link that leaves the project, and MARVIN does not write there"
        ));
    }
    Ok(())
}

fn index_path(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join("memory.md")
}

fn rebuild_memory_index(work_dir: &Path) -> Result<usize, String> {
    let path = index_path(work_dir);
    stays(work_dir, &path)?;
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
            let fact = Fact::parse(slug, &content);
            let again = facts::check_again(work_dir, &fact, None)
                .map_or_else(String::new, |why| format!(" (check again: {why})"));
            // A wikilink, so that a vault draws the edge.
            Some(format!("- [[memory/{slug}|{name}]]{hook}{again}"))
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
        optional("outcome", Kind::Enum(OUTCOMES)),
        optional("tried_for", ANY),
        optional("source", ANY),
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

/// What `remember` was called with.
#[derive(Debug, Default, Clone, Copy)]
struct Told<'a> {
    name: &'a str,
    hook: &'a str,
    body: &'a str,
    kind: Option<&'a str>,
    outcome: Option<&'a str>,
    tried_for: &'a str,
    source: &'a str,
}

/// Why the fields of a tried approach or a source are refused.
fn validate_extra(told: &Told) -> Option<String> {
    for (what, text) in [("tried_for", told.tried_for), ("source", told.source)] {
        if js::len(text) > MAX_HOOK_CHARS {
            return Some(format!(
                "{what} is {} chars (max {MAX_HOOK_CHARS}): one line.",
                js::len(text)
            ));
        }
    }
    if told.kind != Some("tried") {
        return (told.outcome.is_some() || !told.tried_for.is_empty())
            .then(|| "outcome and tried_for belong to type `tried`.".to_string());
    }
    if told.outcome.is_none() || told.tried_for.is_empty() {
        return Some(
            "A tried approach needs `outcome` (worked, did-not-work or partly) and `tried_for`: \
             what it was meant to achieve."
                .into(),
        );
    }
    (js::len(told.body) < MIN_PRACTICE_BODY_CHARS).then(|| {
        format!(
            "Rejected \u{2014} say in the body what was done and what happened (it is {} chars, \
             needs {MIN_PRACTICE_BODY_CHARS}). Without that the next session cannot tell whether \
             it still holds.",
            js::len(told.body)
        )
    })
}

/// The text of a file that is about to be replaced, if there is one.
fn read_kept(path: &Path) -> Result<Option<String>, String> {
    match fsx::read_text(path) {
        Ok(text) => Ok(Some(text)),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(fsx::cannot_be_read(path, &why)),
    }
}

/// Keeps the text that is about to be replaced, the last few of a fact.
fn keep_old(dir: &Path, slug: &str, old: &str) -> Result<(), String> {
    const BETWEEN: &str = "\n\n<!-- marvin:replaced -->\n\n";
    let folder = dir.join("history");
    fs::create_dir_all(&folder).map_err(|e| fsx::node_error(&e, "mkdir", &folder))?;
    let path = folder.join(format!("{slug}.md"));
    let kept = read_kept(&path)?.unwrap_or_default();
    let mut all: Vec<&str> = vec![js::trim(old)];
    all.extend(kept.split(BETWEEN).map(js::trim).filter(|t| !t.is_empty()));
    all.truncate(MAX_HISTORY);
    fsx::write_atomic(&path, format!("{}\n", all.join(BETWEEN)))
}

/// All but the day it was written on.
fn undated(fact: &str) -> String {
    let lines = fact.lines().filter(|l| !l.starts_with("date: "));
    lines.collect::<Vec<_>>().join("\n")
}

impl MemoryTools {
    fn remember(&self, told: &Told) -> ToolResult {
        let refused = validate_remember_payload(told.hook, Some(told.body), told.kind)
            .or_else(|| validate_extra(told));
        if let Some(rejection) = refused {
            return ToolResult::error(rejection);
        }
        let collapsed = js::collapse_ws(told.hook);
        let hook = js::trim(&collapsed);
        let kind = told.kind.unwrap_or("project");
        let slug = slugify(told.name);
        let dir = memory_dir(&self.work_dir);
        let body = if told.body.is_empty() {
            hook
        } else {
            told.body
        };
        let flat = told.name.replace('\n', " ");
        let name = js::trim(&flat);
        let files = facts::files_named(&self.work_dir, &[name, hook, body, told.source]);
        let mut head = format!("name: {name}\ndescription: {hook}\ntype: {kind}\n");
        for (key, value) in [
            ("outcome", told.outcome.unwrap_or_default()),
            ("tried_for", told.tried_for),
            ("source", told.source),
            ("date", js::now_iso().get(..10).unwrap_or_default()),
            ("files", &files.join(", ")),
        ] {
            if !value.is_empty() {
                head.push_str(&format!("{key}: {value}\n"));
            }
        }
        let fact = format!("---\n{head}---\n\n{body}\n");
        let written = (|| {
            let path = dir.join(format!("{slug}.md"));
            let replaced = dir.join("history").join(format!("{slug}.md"));
            for to in [&path, &replaced, &index_path(&self.work_dir)] {
                stays(&self.work_dir, to)?;
            }
            fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
            // One lock for "is it new" and the write, so only one caller saves it.
            let existed = with_keyed_lock(&lock_key("fact", &self.work_dir), || {
                let old = read_kept(&path)?;
                let existed = path.exists();
                if kind == "tried" && !existed {
                    let all = facts::read(&self.work_dir).unwrap_or_default();
                    let tried = all.iter().filter(|f| f.kind == "tried").count();
                    if tried >= MAX_TRIED {
                        return Ok(Err(tried));
                    }
                }
                if let Some(old) = old.filter(|old| undated(old) != undated(&fact)) {
                    keep_old(&dir, &slug, &old)?;
                }
                fsx::write_atomic(&path, &fact).map(|()| Ok(existed))
            })?;
            match existed {
                Err(tried) => Ok(Err(tried)),
                Ok(existed) => {
                    let count = rewrite_memory_index(&self.work_dir)?;
                    Ok::<_, String>(Ok((existed, count)))
                }
            }
        })();
        match written {
            Ok(Ok((existed, count))) => ToolResult::text(format!(
                "{} fact `{slug}` ({kind}). memory index now has {count} fact{}.",
                if existed { "Updated" } else { "Saved" },
                if count == 1 { "" } else { "s" }
            )),
            Ok(Err(tried)) => ToolResult::error(format!(
                "Rejected \u{2014} this project already holds {tried} tried approaches (max \
                 {MAX_TRIED}). Reuse the name of one that this replaces, or put two that say the \
                 same into one. Memory is no log of attempts (ADR-0157)."
            )),
            Err(e) => ToolResult::error(format!("Failed to write memory fact: {e}")),
        }
    }

    fn recall(&self, query: &str, limit: Option<f64>) -> ToolResult {
        let Some(all) = facts::read(&self.work_dir) else {
            return ToolResult::text("No project memory yet (.marvin/memory/ is empty).");
        };
        let searched = format!(
            "searched {} fact{}",
            all.len(),
            if all.len() == 1 { "" } else { "s" }
        );
        let hits = facts::search(&all, query);
        if hits.is_empty() {
            return ToolResult::text(format!("No memory facts match \"{query}\" ({searched})."));
        }
        let changed = facts::git_changes(&self.work_dir, facts::GIT_PATIENCE);
        let lines: Vec<String> = hits
            .into_iter()
            .take(limit.map_or(10, |l| l as usize))
            .map(|fact| {
                let Fact {
                    slug, name, hook, ..
                } = fact;
                let mut line = format!("- {name} \u{2014} {hook}  (.marvin/memory/{slug}.md)");
                let origin = fact.origin();
                if !origin.is_empty() {
                    line.push_str(&format!("\n  {origin}"));
                }
                if let Some(why) = facts::check_again(&self.work_dir, fact, Some(&changed)) {
                    line.push_str(&format!("\n  Check again before you rely on it: {why}."));
                }
                line
            })
            .collect();
        ToolResult::text(format!(
            "Memory facts matching \"{query}\" ({searched}, best first):\n{}",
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
            "remember" => {
                let line = |key: &str| js::collapse_ws(text(key).unwrap_or_default());
                let (tried_for, source) = (line("tried_for"), line("source"));
                self.remember(&Told {
                    name: text("name").unwrap_or_default(),
                    hook: text("hook").unwrap_or_default(),
                    body: js::trim(text("body").unwrap_or_default()),
                    kind: text("type"),
                    outcome: text("outcome"),
                    tried_for: js::trim(&tried_for),
                    source: js::trim(&source),
                })
            }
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
