//! The project's own documents, as the first thing a session reads
//! (`packages/project-context/src/index.ts`).

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js};
use marvin_files::collate;
use marvin_files::links::LinkGuard;
use marvin_files::nodefs;
use marvin_graph::read::{self, Memo, Scope};

use crate::instructions::{Role, resolve_instructions_with, resolve_rules};
use crate::texts;
use crate::util::{fill, join, re};
use crate::{fingerprint, health};

const DEFAULT_FILES: [&str; 4] = [
    "CLAUDE.md",
    "PROJECT_STATUS.md",
    "BUSINESS_OVERVIEW.md",
    "README.md",
];
const INSTRUCTION_FILES: [&str; 5] = [
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    ".claude/CLAUDE.md",
    ".claude/AGENTS.md",
];
const ADR_DIRS: [&str; 3] = ["docs/adr", "docs/adrs", "docs/decisions"];
const MEMORY_FILE: &str = ".marvin/memory.md";
const BACKLOG_FILE: &str = ".marvin/backlog.md";
const LESSONS_FILE: &str = "graphify-out/reflections/LESSONS.md";
const MEMORY_WHOLE_TOKENS: usize = 400;
const MEMORY_NEWEST: usize = 5;
const MEMORY_HOOK_UNITS: usize = 110;
const BACKLOG_TAIL_TOKENS: usize = 1000;
const LESSONS_TAIL_TOKENS: usize = 1200;
const ADR_RECENT: usize = 20;
const CONTEXT_TOKEN_BUDGET: usize = 90_000;
const RULE: &str = "\n\n---\n\n";

#[derive(Default)]
pub struct ContextOptions {
    /// Only the first message of a session gets the documents.
    pub first_message: bool,
    /// The environment the graph is read with.
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSection {
    pub label: &'static str,
    pub approx_tokens: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ContextBlocks {
    pub text: String,
    pub breakdown: Vec<ContextSection>,
}

/// Four UTF-16 units a token.
pub fn approx_tokens(s: &str) -> usize {
    js::len(s).div_ceil(4)
}

/// Empty when there is nothing, and when the folder cannot be read.
pub async fn project_context(root: &Path, options: ContextOptions) -> ContextBlocks {
    let root = nodefs::normalize(&root.to_string_lossy());
    tokio::task::spawn_blocking(move || build(&root, &options))
        .await
        .unwrap_or_default()
}

/// The project folder, and the check on everything read from it.
struct Project<'a> {
    root: &'a str,
    guard: LinkGuard,
}

impl Project<'_> {
    /// A regular file of the project, as Node reads it as text.
    fn read(&self, path: &str) -> Option<String> {
        if !self.guard.allows(path) || !fs::metadata(path).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn names(&self, dir: &str) -> Vec<String> {
        if !fs::metadata(dir).is_ok_and(|m| m.is_dir()) || !self.guard.allows(dir) {
            return Vec::new();
        }
        let mut names = fsx::read_dir_names(dir.as_ref()).unwrap_or_default();
        names.sort();
        names
    }

    fn relative(&self, path: &str) -> String {
        nodefs::relative(self.root, path)
    }
}

/// `None` when an instruction file is there and cannot be read: the original
/// then has no context at all.
fn documents(project: &Project) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for rel in DEFAULT_FILES {
        if rel != "CLAUDE.md" {
            let content = project.read(&join(project.root, rel));
            if let Some(content) = content.as_deref().map(js::trim)
                && !content.is_empty()
            {
                out.push(format!("## {rel}\n\n{content}"));
            }
            continue;
        }
        let resolved = resolve_instructions_with(project.root, project.root, &project.guard)?;
        // The resolver passes a root file by when it leads out; this names it.
        for file in INSTRUCTION_FILES {
            project.guard.allows(&join(project.root, file));
        }
        let imported: Vec<String> = resolved
            .files
            .iter()
            .filter(|(_, role)| *role == Role::Imported)
            .map(|(path, _)| project.relative(path))
            .collect();
        for (at, section) in resolved.sections.iter().enumerate() {
            let mut heading = project.relative(&section.path);
            if at == 0 && !imported.is_empty() {
                heading = fill(texts::IMPORTS_HEADING, &[&heading, &imported.join(", ")]);
            }
            out.push(format!("## {heading}\n\n{}", js::trim(&section.text)));
        }
        let rules = resolve_rules(project.root)?;
        for rule in &rules.always {
            let heading = project.relative(&rule.path);
            out.push(format!("## {heading}\n\n{}", js::trim(&rule.text)));
        }
        if !rules.skipped.is_empty() {
            let list: Vec<String> = rules
                .skipped
                .iter()
                .map(|(path, why)| format!("`{}` ({why})", project.relative(path)))
                .collect();
            out.push(fill(texts::SKIPPED_NOTE, &[&list.join(", ")]));
        }
        let duplicate = resolved.files.iter().find(|(_, r)| *r == Role::Duplicate);
        if let Some((path, _)) = duplicate {
            out.push(fill(texts::DUPLICATE_NOTE, &[&project.relative(path)]));
        }
    }
    Some(out)
}

/// The first `#`, `##` or `###` heading in the first 40 lines.
fn heading(content: &str) -> Option<String> {
    static HEADING: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&format!(
            r"^#{{1,3}}{ws}+({dot}+[^{set}]){ws}*$",
            ws = js::WS,
            dot = js::DOT,
            set = js::WS.trim_start_matches('[').trim_end_matches(']'),
        ))
    });
    content.split('\n').take(40).find_map(|line| {
        Some(
            HEADING
                .captures(js::trim(line))?
                .get(1)?
                .as_str()
                .to_string(),
        )
    })
}

/// The leading number of a decision's file name, else the name.
fn adr_ref(name: &str) -> &str {
    let base = name.strip_suffix(".md").unwrap_or(name);
    let digits = base.bytes().take_while(u8::is_ascii_digit).count();
    match base.get(digits..) {
        Some(rest) if (3..=5).contains(&digits) && rest.starts_with('-') => {
            base.get(..digits).unwrap_or(base)
        }
        _ => base,
    }
}

/// Titles only, the most recently changed last.
fn adr_block(project: &Project) -> String {
    let mut found: Vec<(f64, String, String)> = Vec::new();
    for dir in ADR_DIRS {
        let full = join(project.root, dir);
        for name in project.names(&full) {
            if !name.ends_with(".md") {
                continue;
            }
            let path = format!("{full}/{name}");
            let (Some(content), Ok(meta)) = (project.read(&path), fs::metadata(&path)) else {
                continue;
            };
            let title = heading(&content)
                .unwrap_or_else(|| name.strip_suffix(".md").unwrap_or(&name).to_string());
            found.push((fsx::mtime_ms(&meta), name, title));
        }
    }
    if found.is_empty() {
        return String::new();
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total = found.len().to_string();
    let recent = found
        .get(found.len().saturating_sub(ADR_RECENT)..)
        .unwrap_or_default();
    let index: Vec<String> = recent
        .iter()
        .map(|(_, name, title)| format!("- {} {title}", adr_ref(name)))
        .collect();
    let listed = if recent.len() < found.len() {
        fill(texts::ADR_SOME, &[&recent.len().to_string(), &total])
    } else {
        fill(texts::ADR_ALL, &[&total])
    };
    let dirs = ADR_DIRS.map(|d| format!("`{d}`")).join(" / ");
    fill(
        texts::ADR_BLOCK,
        &[&total, &listed, &dirs, &index.join("\n")],
    )
}

/// `^key:\s*(.+)$` under the `m` flag, trimmed.
fn field<'a>(content: &'a str, pattern: &regex::Regex) -> Option<&'a str> {
    Some(js::trim(pattern.captures(content)?.get(1)?.as_str()))
}

fn line_field(key: &str) -> regex::Regex {
    re(&format!(
        r"(?:\A|[\n\r\x{{2028}}\x{{2029}}]){key}:{}*({}+)",
        js::WS,
        js::DOT
    ))
}

/// How many facts there are, and a line for each of the newest.
fn newest_facts(project: &Project, index: &str) -> (usize, Vec<String>) {
    static NAME: LazyLock<regex::Regex> = LazyLock::new(|| line_field("name"));
    static HOOK: LazyLock<regex::Regex> = LazyLock::new(|| line_field("description"));
    static ITEM: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"(?:\A|[\n\r\x{{2028}}\x{{2029}}])-{}", js::WS)));
    let dir = join(project.root, ".marvin/memory");
    let mut dated: Vec<(f64, String)> = project
        .names(&dir)
        .into_iter()
        .filter(|f| f.ends_with(".md") && project.guard.allows(&format!("{dir}/{f}")))
        .map(|f| {
            let at = fs::metadata(format!("{dir}/{f}")).map_or(0.0, |m| fsx::mtime_ms(&m));
            (at, f)
        })
        .collect();
    dated.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| collate::compare(&a.1, &b.1))
    });
    let lines = dated
        .iter()
        .take(MEMORY_NEWEST)
        .filter_map(|(_, file)| {
            let content = project.read(&format!("{dir}/{file}"))?;
            let slug = file.strip_suffix(".md").unwrap_or(file);
            let name = field(&content, &NAME).unwrap_or(slug);
            let mut hook = field(&content, &HOOK).unwrap_or_default().to_string();
            if js::len(&hook) > MEMORY_HOOK_UNITS {
                hook = format!("{}…", js::slice_to(&hook, MEMORY_HOOK_UNITS - 1));
            }
            if !hook.is_empty() {
                hook = format!(" — {hook}");
            }
            Some(fill(texts::NEWEST_LINE, &[name, &hook, slug]))
        })
        .collect();
    let count = match dated.len() {
        // A line is counted once even where two line breaks meet.
        0 => index
            .split(['\n', '\r', '\u{2028}', '\u{2029}'])
            .filter(|l| ITEM.is_match(l))
            .count(),
        n => n,
    };
    (count, lines)
}

fn memory_block(project: &Project) -> String {
    let content = project.read(&join(project.root, MEMORY_FILE));
    let Some(content) = content.as_deref().map(js::trim).filter(|c| !c.is_empty()) else {
        return String::new();
    };
    if approx_tokens(content) <= MEMORY_WHOLE_TOKENS {
        let values = [MEMORY_FILE, texts::MEMORY_RULES, content];
        return fill(texts::MEMORY_WHOLE, &values);
    }
    let (count, lines) = newest_facts(project, content);
    let head = [
        MEMORY_FILE,
        texts::MEMORY_RULES,
        &count.to_string(),
        MEMORY_FILE,
    ];
    let mut block = fill(texts::MEMORY_MANY, &head);
    if !lines.is_empty() {
        block.push_str(&fill(texts::MEMORY_NEWEST_HEAD, &[&lines.join("\n")]));
    }
    block
}

/// The newest `tokens` of a running log, and whether older text was left out.
fn tail(s: &str, tokens: usize) -> (String, bool) {
    let max = tokens * 4;
    let length = js::len(s);
    if length <= max {
        return (s.to_string(), false);
    }
    let mut skip = length - max;
    let mut rest = s.chars();
    let mut out = String::new();
    while skip > 0 {
        let Some(c) = rest.next() else { break };
        // Half a character left over reads as the replacement character.
        if c.len_utf16() > skip {
            out.push('\u{fffd}');
        }
        skip = skip.saturating_sub(c.len_utf16());
    }
    out.push_str(rest.as_str());
    (out, true)
}

fn lessons_block(project: &Project) -> String {
    let content = project.read(&join(project.root, LESSONS_FILE));
    let Some(content) = content.as_deref().map(js::trim).filter(|c| !c.is_empty()) else {
        return String::new();
    };
    let (text, clipped) = tail(content, LESSONS_TAIL_TOKENS);
    let mark = if clipped { texts::TAIL_MARK } else { "" };
    fill(texts::LESSONS, &[LESSONS_FILE, mark, &text])
}

fn backlog_block(project: &Project) -> String {
    let content = project.read(&join(project.root, BACKLOG_FILE));
    let Some(content) = content
        .as_deref()
        .map(js::trim)
        .filter(|c| !c.is_empty() && !c.contains("_No open backlog items._"))
    else {
        return String::new();
    };
    let (text, clipped) = tail(content, BACKLOG_TAIL_TOKENS);
    let mark = if clipped { texts::TAIL_MARK } else { "" };
    let mut block = fill(texts::BACKLOG, &[BACKLOG_FILE, mark]);
    if clipped {
        block.push_str(texts::BACKLOG_CLIPPED);
    }
    block.push_str("\n\n");
    block.push_str(&text);
    block
}

fn graph_block(project: &Project, env: &[(String, String)]) -> String {
    let path = read::graph_path(project.root, Scope::Code);
    // A link out of the project would put another project's names here.
    if !project.guard.allows(&path) {
        return String::new();
    }
    let Ok(summary) = read::summarize(&Memo::default(), env, &path) else {
        return String::new();
    };
    if !summary.ok {
        return String::new();
    }
    let gods: Vec<String> = summary
        .god_nodes
        .iter()
        .take(8)
        .map(|g| fill(texts::GRAPH_GOD, &[&g.label, &g.id, &g.degree.to_string()]))
        .collect();
    let communities: Vec<String> = summary
        .communities
        .iter()
        .take(6)
        .map(|c| {
            let labels: Vec<&str> = c.sample_labels.iter().take(4).map(String::as_str).collect();
            let values = [
                &js::number_to_string(c.id),
                &c.size.to_string(),
                &labels.join(" · "),
            ];
            fill(texts::GRAPH_COMMUNITY, &values.map(String::as_str))
        })
        .collect();
    let values = [
        summary.nodes.to_string(),
        summary.edges.to_string(),
        summary.communities_total.to_string(),
        summary.updated_at.unwrap_or_else(|| "unknown".into()),
        gods.join("\n"),
        communities.join("\n"),
    ];
    fill(texts::GRAPH, &values.each_ref().map(String::as_str))
}

fn section(out: &mut Vec<ContextSection>, label: &'static str, tokens: usize) {
    if tokens > 0 {
        out.push(ContextSection {
            label,
            approx_tokens: tokens,
        });
    }
}

fn build(root: &str, options: &ContextOptions) -> ContextBlocks {
    // One guard per build: what it refuses is named once, at the end.
    let guard = LinkGuard::new(root);
    let health = health::block(root, &guard);
    let (made_of, audit) = fingerprint::blocks(root, &guard);
    let mut breakdown = Vec::new();
    if !options.first_message {
        if health.is_empty() && audit.is_empty() {
            return ContextBlocks::default();
        }
        section(&mut breakdown, "Workflow health", approx_tokens(&health));
        section(&mut breakdown, "Skill audit", approx_tokens(&audit));
        let parts: Vec<&str> = [&health, &audit]
            .into_iter()
            .filter(|p| !p.is_empty())
            .map(String::as_str)
            .collect();
        return ContextBlocks {
            text: format!("{}{}", texts::HEADER_ONGOING, parts.join(RULE)),
            breakdown,
        };
    }

    let project = Project { root, guard };
    let Some(mut sections) = documents(&project) else {
        return ContextBlocks::default();
    };
    let mut docs: usize = sections.iter().map(|s| approx_tokens(s)).sum();
    let mut add = |block: String| {
        let tokens = approx_tokens(&block);
        if !block.is_empty() {
            sections.push(block);
        }
        tokens
    };
    let adr = add(adr_block(&project));
    let memory = add(memory_block(&project));
    add(lessons_block(&project));
    let backlog = add(backlog_block(&project));
    let graph = graph_block(&project, &options.env);
    let refused = project.guard.notices().join("\n");
    if !refused.is_empty() {
        docs += approx_tokens(&refused);
        sections.push(refused);
    }

    if sections.is_empty() && graph.is_empty() && health.is_empty() {
        return ContextBlocks::default();
    }
    let documents = sections.join(RULE);
    let body: Vec<&str> = [&health, &audit, &made_of, &graph, &documents]
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(String::as_str)
        .collect();
    let body = body.join(RULE);
    section(&mut breakdown, "Workflow health", approx_tokens(&health));
    section(&mut breakdown, "Skill audit", approx_tokens(&audit));
    section(
        &mut breakdown,
        "Project fingerprint",
        approx_tokens(&made_of),
    );
    section(&mut breakdown, "Knowledge graph", approx_tokens(&graph));
    section(&mut breakdown, "Project docs", docs);
    section(&mut breakdown, "ADR titles", adr);
    section(&mut breakdown, "Project memory", memory);
    section(&mut breakdown, "Project backlog", backlog);

    let mut text = format!("{}{body}", texts::HEADER);
    let tokens = approx_tokens(&text);
    if tokens > CONTEXT_TOKEN_BUDGET {
        let thousands = (tokens + 500) / 1000;
        let note = fill(texts::LARGE_NOTE, &[&thousands.to_string()]);
        text = format!("{}{note}{body}", texts::HEADER);
    }
    ContextBlocks { text, breakdown }
}
