//! The design rules before and after a tool call (`design-hooks.ts`).
//!
//! The order of the rules in [`run_design_hooks`] decides which text the model
//! reads when a call breaks several; keep it.

use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{js, projects::slugify_work_dir};
use marvin_files::nodefs::basename;
use marvin_graph::read;
use marvin_policy::policy::is_subagent_dispatch;
use marvin_practice::{BuiltinGate, RuleCtx};
use marvin_settings::profiles::{self, At, Item, State};
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use crate::adr::{is_exempt_from_adr_triggers, match_adr_trigger};
use crate::bash_search::{
    self, Access, BACKGROUND_JOB_TOOL, Kind, NARROW_READ_MAX_LINES, is_inside_cwd, is_source_file,
    truncate,
};
use crate::brake::{
    NO_ADVISOR, NO_SKILLS, NO_TASK_LIST, every_time, let_go, lifts, no_graph, not_installed,
    silent_without_graph,
};
use crate::commit::{
    Reads, Review, ShipDiff, Stop, classify_ship_diff, collect_commit_diff, commit_dir, is_doc_only,
};
use crate::commit_command::{CommitCommand, parse_commit_command};
use crate::facts::skills_first_facts;
use crate::merge::{self, Merge};
use crate::numbered::{MERGED, Numbered, collect_elsewhere, find_collisions, sequence_token};
use crate::reviewed::{Before, foreign_review, line_of, review_of};
use crate::search_stdin::searches_without_path;
use crate::state::{DesignCtx, Effect, Marks, Mode, SessionFacts, Snapshot, Tree, turn_key};
use crate::util::{clock, fancy, fill, plural, re};
use crate::{posix, texts};

pub const ADVISOR_SUBAGENT_TYPE: &str = "advisor";
const GRAPH_DRIFT_NOVEL_FILE_THRESHOLD: u32 = 7;
const GRAPH_DRIFT_MAX_NUDGES: u32 = 1;
const GRAPH_DRIFT_DENY_THRESHOLD: u32 = 25;
pub(crate) const BUILTIN_GATE_MAX_DENIES: u32 = 2;
const MARVIN_SKILLS_PLUGIN: &str = "marvin-project-local";

pub(crate) fn telemetry(effects: &mut Vec<Effect>, fields: Value) {
    effects.push(Effect::Telemetry(fields));
}

fn fired(effects: &mut Vec<Effect>, id: &str) {
    effects.push(Effect::RuleFired {
        id: id.to_string(),
        bypass: false,
    });
}

fn bypassed(effects: &mut Vec<Effect>, id: &str) {
    effects.push(Effect::RuleFired {
        id: id.to_string(),
        bypass: true,
    });
}

pub(crate) fn string<'a>(input: &'a Value, key: &str) -> &'a str {
    input.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn pick_path<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|k| input.get(*k).and_then(Value::as_str))
        .find(|v| !v.is_empty())
}

pub(crate) fn is_edit(tool: &str) -> bool {
    matches!(tool, "Edit" | "Write" | "NotebookEdit")
}

fn absolute_in(dir: &str, path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        posix::join(dir, path)
    }
}

/// The accesses of a shell call, without the files this turn created.
fn bash_accesses(ctx: &DesignCtx, input: &Value) -> Vec<Access> {
    let command = string(input, "command");
    if js::trim(command).is_empty() {
        return Vec::new();
    }
    bash_search::classify_bash_source_access(command, &ctx.session_cwd, &ctx.cwd)
        .into_iter()
        .map(|mut a| {
            a.files.retain(|f| !ctx.created_files.contains(f));
            a
        })
        .filter(|a| !a.files.is_empty() || !a.dirs.is_empty())
        .collect()
}

fn skill_run_of(tool: &str, input: &Value) -> Option<String> {
    if tool != "Skill" {
        return None;
    }
    let name = input.get("skill").and_then(Value::as_str)?;
    Some(marvin_settings::brief::normalise_skill_name(name)).filter(|n| !n.is_empty())
}

fn is_advisor(input: &Value) -> bool {
    let lower = |key| js::trim(string(input, key)).to_lowercase();
    lower("subagent_type") == ADVISOR_SUBAGENT_TYPE || lower("description").starts_with("advisor:")
}

/// A review counts for the turn it ran in, and until the next commit.
pub(crate) fn review_satisfied(tree: &Tree, skill: Review, turn_id: &str) -> bool {
    let mark = match skill {
        Review::PrReview => tree.pr_review,
        Review::SecurityAudit => tree.security_audit,
    };
    mark.is_some_and(|m| {
        m.turn == turn_key(turn_id) || tree.last_commit.is_none_or(|c| m.seq > c.seq)
    })
}

pub(crate) fn has_skill_run(tree: &Tree, turn_id: &str, skill: &str) -> bool {
    if let Some(review) = review_of(skill) {
        return review_satisfied(tree, review, turn_id);
    }
    let name = foreign_review(skill)
        .unwrap_or_else(|| marvin_settings::brief::normalise_skill_name(skill));
    tree.ran.contains_key(&name)
}

/// What was read about the commit a call makes, once for the whole call.
#[derive(Default)]
struct Committing {
    diff: Option<ShipDiff>,
    /// The merge it ends, for the ship review alone.
    merge: Option<Merge>,
    /// Numbered files the commit adds, and what is numbered beside them
    /// elsewhere.
    added: Vec<String>,
    elsewhere: Vec<Numbered>,
    /// Why some of it is missing.
    skipped: Option<String>,
}

impl Committing {
    /// What the ship review counts.
    fn reviewed(&self) -> Option<&ShipDiff> {
        match &self.merge {
            Some(Merge::Own { diff, .. }) => Some(diff),
            _ => self.diff.as_ref(),
        }
    }
}

/// All that the checks need from git, read before the checkout is locked and
/// under one deadline. Past it, or on a git error, the checks that need the
/// missing part let the call pass.
async fn read_commit(
    marks: &Marks,
    ctx: &DesignCtx,
    parsed: &CommitCommand,
    command: &str,
    line: &str,
) -> Committing {
    let reads = Reads {
        cap: &marks.git,
        until: Some(Instant::now() + ctx.commit_deadline),
    };
    let mut facts = read_sealed(reads, ctx, parsed).await;
    if let Some(sealed) = &facts.diff {
        let call = merge::Call {
            cwd: &ctx.session_cwd,
            command,
            parsed,
            line,
        };
        facts.merge = merge::open_merge(reads, &call, sealed).await;
    }
    facts
}

async fn read_sealed(reads: Reads<'_>, ctx: &DesignCtx, parsed: &CommitCommand) -> Committing {
    let mut facts = Committing::default();
    if parsed.unread {
        facts.skipped = Some("the command was too much to read to its end".into());
        return facts;
    }
    let late = || {
        Some(format!(
            "deadline of {} ms passed",
            ctx.commit_deadline.as_millis()
        ))
    };
    match collect_commit_diff(reads, &ctx.session_cwd, parsed).await {
        Ok(Some(diff)) => facts.diff = Some(diff),
        Ok(None) => facts.skipped = Some("git could not read the commit".into()),
        Err(_) => facts.skipped = late(),
    }
    let Some(diff) = &facts.diff else {
        return facts;
    };
    // "New" is asked of the tree that commits (a tab's own HEAD), and only of
    // numbered names.
    let tree = commit_dir(&ctx.session_cwd, parsed);
    let mut added = Vec::new();
    for f in &diff.files {
        if sequence_token(f).is_none() {
            continue;
        }
        let object = format!("HEAD:{f}");
        match reads.git(&tree, &["cat-file", "-e", &object], 3000).await {
            Ok(_) => {}
            Err(Stop::Git(_)) => added.push(f.clone()),
            Err(Stop::Late) => {
                facts.skipped = late();
                return facts;
            }
        }
    }
    if !added.is_empty() {
        match collect_elsewhere(reads, &tree, &added, &diff.names()).await {
            Ok(elsewhere) => {
                facts.added = added;
                facts.elsewhere = elsewhere;
            }
            Err(_) => facts.skipped = late(),
        }
    }
    facts
}

/// The commit a call makes, when it is a shell call that makes one.
fn commit_of(tool: &str, input: &Value) -> Option<CommitCommand> {
    (tool == "Bash")
        .then(|| input.get("command").and_then(Value::as_str))
        .flatten()
        .and_then(parse_commit_command)
}

/// Counts an allowed call: what was read, run, edited or committed.
#[allow(clippy::too_many_arguments)]
fn record(
    ctx: &mut DesignCtx,
    marks: &Marks,
    tree: &mut Tree,
    tool: &str,
    input: &Value,
    commit: Option<&Committing>,
    effects: &mut Vec<Effect>,
) {
    if let Some(name) = skill_run_of(tool, input) {
        tree.ran.insert(name.clone(), marks.mark(&ctx.turn_id));
        if ctx.spine_session.is_some() {
            effects.push(Effect::SkillRan(name));
        }
    }
    if tool == "TodoWrite"
        && let Some(session) = &ctx.spine_session
    {
        marks.spine(session, |s| s.todo_since_commit = true);
        return;
    }
    if tool == "Bash"
        && let Some(commit) = commit
    {
        // ADR-0158: a commit that got this far without the review it needed is
        // on record, for whoever would take this branch for reviewed. The rule
        // can be off, only advise, give way after two refusals, or be measured.
        let missed: Vec<String> = match commit.reviewed() {
            Some(diff) => classify_ship_diff(diff)
                .iter()
                .filter(|n| !review_satisfied(tree, n.skill, &ctx.turn_id))
                .map(|n| n.skill.name().to_string())
                .collect(),
            // What could not be read was not looked at either.
            None => vec![Review::PrReview.name().to_string()],
        };
        if !missed.is_empty() {
            effects.push(Effect::Unreviewed(missed));
        }
        if let Some(Merge::Own {
            diff,
            line,
            left_out,
        }) = &commit.merge
        {
            telemetry(
                effects,
                json!({"kind": "ship.review.merge", "turnId": ctx.turn_id, "tool": tool,
                    "line": line, "leftOut": left_out, "files": diff.files.len(),
                    "changedLines": diff.changed_lines}),
            );
        }
        tree.last_commit = Some(marks.mark(&ctx.turn_id));
        if let Some(session) = &ctx.spine_session {
            static KEPT: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^(\.marvin|docs)/"));
            let files = commit
                .diff
                .as_ref()
                .map(ShipDiff::names)
                .unwrap_or_default();
            if files.iter().any(|f| !KEPT.is_match(f) && !is_doc_only(f)) {
                effects.push(Effect::EditedAt(js::now_iso()));
            }
            effects.push(Effect::CommittedPaths(files));
            marks.spine(session, |s| {
                s.commits += 1;
                s.todo_since_commit = false;
            });
        }
    }
    if marvin_practice::asks_the_graph(tool) {
        ctx.graph_call_count += 1;
        if marvin_practice::asks_for_the_impact(tool) {
            ctx.change_impact_call_count += 1;
        }
        ctx.novel_files_since_graph = 0;
        ctx.charged_files.clear();
        ctx.graphify_nudge_count = 0;
        ctx.graph_drift_deny_fired = false;
        return;
    }
    if is_edit(tool) {
        record_edit(ctx, tool, input, effects);
        return;
    }
    if is_subagent_dispatch(tool) {
        let backgrounded = input.get("run_in_background") == Some(&Value::Bool(true));
        if is_advisor(input) && !backgrounded {
            ctx.advisor_call_count += 1;
            telemetry(
                effects,
                json!({"kind": "advisor.consult.recorded", "turnId": ctx.turn_id, "tool": tool,
                    "advisorCallCount": ctx.advisor_call_count}),
            );
        }
        return;
    }
    match tool {
        "Read" => {
            let Some(target) = pick_path(input, &["file_path", "path"]) else {
                return;
            };
            if is_source_file(target) && is_inside_cwd(&ctx.cwd, target) {
                ctx.source_files_read += 1;
                ctx.file_reads += 1;
                if ctx.seen_source_files.insert(target.to_string()) {
                    ctx.novel_files_since_graph += 1;
                    ctx.charged_files.insert(target.to_string());
                    ctx.drift_charges += 1;
                }
            }
        }
        "Bash" => record_shell_reads(ctx, input),
        "Grep" | "Glob" => {
            let pattern = input.get("pattern").and_then(Value::as_str);
            let path = pick_path(input, &["path"]).or(pattern).unwrap_or(&ctx.cwd);
            if is_inside_cwd(&ctx.cwd, path) {
                let key = format!("{tool}:{}", pattern.unwrap_or(path));
                ctx.source_files_read += 1;
                ctx.file_reads += 1;
                if ctx.seen_source_files.insert(key) {
                    ctx.novel_files_since_graph += 1;
                    ctx.drift_charges += 1;
                }
            }
        }
        _ => {}
    }
}

fn record_edit(ctx: &mut DesignCtx, tool: &str, input: &Value, effects: &mut Vec<Effect>) {
    static MARVIN_DIR: LazyLock<regex::Regex> = LazyLock::new(|| re(r"(^|[\\/])\.marvin[\\/]"));
    let Some(target) = pick_path(input, &["file_path", "notebook_path", "path"]) else {
        return;
    };
    if is_source_file(target) && is_inside_cwd(&ctx.cwd, target) {
        ctx.edited_files.insert(target.to_string());
    }
    if ctx.spine_session.is_some()
        && let Some(rel) = posix::inside(&ctx.session_cwd, target)
        && !MARVIN_DIR.is_match(&rel)
    {
        effects.push(Effect::EditedAt(js::now_iso()));
        effects.push(Effect::EditedPaths(vec![rel]));
    }
    if tool == "Write" {
        ctx.created_files
            .insert(absolute_in(&ctx.session_cwd, target));
    }
    if ctx.charged_files.remove(target) {
        ctx.novel_files_since_graph = ctx.novel_files_since_graph.saturating_sub(1);
        ctx.drift_refunds += 1;
    }
}

fn record_shell_reads(ctx: &mut DesignCtx, input: &Value) {
    let accesses = bash_accesses(ctx, input);
    if accesses.is_empty() {
        return;
    }
    ctx.source_files_read += 1;
    ctx.bash_reads += 1;
    for a in accesses {
        let prefixed = |list: &[String]| -> Vec<String> {
            list.iter().map(|x| format!("{}:{x}", a.tool)).collect()
        };
        let keys = if a.kind == Kind::Read {
            a.files.clone()
        } else if !a.dirs.is_empty() {
            prefixed(&a.dirs)
        } else {
            prefixed(&a.files)
        };
        for key in keys {
            let seen = if a.kind == Kind::Read {
                key.clone()
            } else {
                format!("Bash:{key}")
            };
            if !ctx.seen_source_files.insert(seen) {
                continue;
            }
            ctx.novel_files_since_graph += 1;
            ctx.drift_charges += 1;
            if a.kind == Kind::Read {
                ctx.charged_files.insert(key);
            }
        }
    }
}

fn is_structural_search(ctx: &DesignCtx, tool: &str, input: &Value) -> bool {
    match tool {
        "Grep" | "Glob" => true,
        "Bash" => !bash_accesses(ctx, input).is_empty(),
        "Read" => pick_path(input, &["file_path", "path"]).is_some_and(|t| {
            is_source_file(t) && is_inside_cwd(&ctx.cwd, t) && !ctx.seen_source_files.contains(t)
        }),
        _ => false,
    }
}

/// `p` as the project names it, a worktree's copy as the original file.
pub(crate) fn repo_relative(work_dir: &str, p: &str) -> String {
    static WORKTREE: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"^\.marvin/worktrees/[^/]+/({}*)$", js::DOT)));
    let rel = if p.starts_with('/') {
        posix::relative(work_dir, p)
    } else {
        p.to_string()
    };
    let rel = rel.strip_prefix("./").unwrap_or(&rel);
    WORKTREE
        .captures(rel)
        .and_then(|c| c.get(1))
        .map_or(rel, |m| m.as_str())
        .to_string()
}

fn pointed_at(ctx: &DesignCtx, rel: &str) -> bool {
    ctx.graph_pointers.contains(rel)
        || ctx
            .graph_pointers
            .iter()
            .any(|p| rel.ends_with(&format!("/{p}")) || p.ends_with(&format!("/{rel}")))
}

fn dir_holds_pointer(ctx: &DesignCtx, dir: &str) -> bool {
    // The whole repository is never "narrowed".
    if dir.is_empty() || dir == "." {
        return false;
    }
    let (head, inner) = (format!("{dir}/"), format!("/{dir}/"));
    ctx.graph_pointers
        .iter()
        .any(|p| p.starts_with(&head) || p.contains(&inner))
}

/// Lines of a file the model asks for whole; `None` when it cannot be read.
/// `Some(None)` is a file too large to count.
fn line_count(path: &str) -> Option<Option<usize>> {
    const MAX_UNITS: usize = 4 * 1024 * 1024;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    // A UTF-16 unit takes at most three bytes.
    if meta.len() > 3 * MAX_UNITS as u64 {
        return Some(None);
    }
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    if js::len(&text) > MAX_UNITS {
        return Some(None);
    }
    Some(Some(1 + text.bytes().filter(|b| *b == b'\n').count()))
}

fn check_graph_pointer(ctx: &DesignCtx, tool: &str, input: &Value) -> Option<String> {
    if !ctx.has_graph || ctx.graph_call_count == 0 || tool != "Bash" {
        return None;
    }
    let mut problems = Vec::new();
    for a in bash_accesses(ctx, input) {
        if a.kind == Kind::Read {
            if a.narrow {
                continue;
            }
            for f in &a.files {
                let size = match line_count(f) {
                    Some(Some(n)) if n as f64 > NARROW_READ_MAX_LINES => format!("{n} lines"),
                    Some(None) => "very large".into(),
                    _ => continue,
                };
                let rel = repo_relative(&ctx.cwd, f);
                let mut problem = fill(texts::GP_PROBLEM_READ, &[&a.tool, &rel, &size]);
                if pointed_at(ctx, &rel) {
                    problem.push_str(texts::GP_POINTED);
                }
                problems.push(problem);
            }
            continue;
        }
        // A search of named files is already narrow.
        let shown: Vec<String> = a
            .dirs
            .iter()
            .filter(|d| !dir_holds_pointer(ctx, &repo_relative(&ctx.cwd, d)))
            .map(|d| {
                let rel = repo_relative(&ctx.cwd, d);
                if rel.is_empty() { ".".into() } else { rel }
            })
            .collect();
        if !shown.is_empty() {
            problems.push(fill(texts::GP_SEARCH, &[&a.tool, &shown.join(", ")]));
        }
    }
    if problems.is_empty() {
        return None;
    }
    let shown = problems
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    let more = if problems.len() > 3 {
        format!("; and {} more", problems.len() - 3)
    } else {
        String::new()
    };
    let example = ctx
        .graph_pointers
        .first()
        .map(|p| fill(texts::GP_EXAMPLE, &[p]))
        .unwrap_or_default();
    Some(format!(
        "{}{example}{}",
        fill(
            texts::GP_MSG,
            &[&shown, &more, &(NARROW_READ_MAX_LINES as u32).to_string()]
        ),
        texts::GP_TAIL
    ))
}

const LONG_DOCUMENT: usize = 300;

/// The Markdown files a call reads from the first line to the last.
fn whole_documents(ctx: &DesignCtx, tool: &str, input: &Value) -> Vec<String> {
    let absolute = |f: &str| {
        if f.starts_with('/') {
            f.to_string()
        } else {
            posix::join(&ctx.session_cwd, f)
        }
    };
    let part = |key| input.get(key).is_some_and(|v| !v.is_null());
    match tool {
        "Read" if !part("offset") && !part("limit") => Some(string(input, "file_path"))
            .filter(|f| marvin_graph::is_document(f))
            .map(absolute)
            .into_iter()
            .collect(),
        "Bash" => string(input, "command")
            .split(['\n', ';', '&'])
            // What goes on into another program may be cut there.
            .filter(|c| !c.contains(['|', '>', '<', '$', '*']))
            .filter_map(|c| c.trim().strip_prefix("cat "))
            .flat_map(str::split_whitespace)
            .map(|w| w.trim_matches(['"', '\'']))
            .filter(|w| !w.starts_with('-') && marvin_graph::is_document(w))
            .map(absolute)
            .collect(),
        _ => Vec::new(),
    }
}

/// A long document the knowledge graph has, read whole: once per session.
fn check_document_read(
    ctx: &DesignCtx,
    marks: &Marks,
    tool: &str,
    input: &Value,
) -> Option<String> {
    let session = ctx.session_id.as_deref().unwrap_or(&ctx.session_cwd);
    for path in whole_documents(ctx, tool, input) {
        let rel = repo_relative(&ctx.cwd, &path);
        if rel.starts_with(['.', '/']) || ctx.created_files.contains(&path) {
            continue;
        }
        let Some(Some(lines)) = line_count(&path).filter(|n| n.is_none_or(|n| n > LONG_DOCUMENT))
        else {
            continue;
        };
        let graph = read::graph_path(&ctx.cwd, read::Scope::Knowledge);
        let known = read::load(&marks.graphs, &[], &graph).is_some_and(|doc| {
            let named = |f: &str| f == rel || f == path || repo_relative(&ctx.cwd, f) == rel;
            doc.nodes.iter().filter_map(|n| n.file()).any(named)
        });
        if known && marks.first_note(session, &rel) {
            return Some(fill(
                texts::GP_DOCUMENT,
                &[&rel, &lines.to_string(), &rel, &rel],
            ));
        }
    }
    None
}

fn check_graph_drift(ctx: &mut DesignCtx, tool: &str, input: &Value) -> Option<String> {
    if !ctx.has_graph
        || ctx.graphify_nudge_count >= GRAPH_DRIFT_MAX_NUDGES
        || ctx.novel_files_since_graph < GRAPH_DRIFT_NOVEL_FILE_THRESHOLD
        || !is_structural_search(ctx, tool, input)
    {
        return None;
    }
    ctx.graphify_nudge_count += 1;
    ctx.graphify_nudge_total += 1;
    Some(fill(
        texts::DRIFT_NUDGE,
        &[&ctx.novel_files_since_graph.to_string()],
    ))
}

fn check_graph_drift_deny(
    ctx: &mut DesignCtx,
    tool: &str,
    input: &Value,
    always: bool,
) -> Option<String> {
    if silent_without_graph(ctx, always)
        || (ctx.graph_drift_deny_fired && !always)
        || ctx.novel_files_since_graph < GRAPH_DRIFT_DENY_THRESHOLD
        || !is_structural_search(ctx, tool, input)
    {
        return None;
    }
    ctx.graph_drift_deny_fired = true;
    Some(fill(
        texts::DRIFT_DENY,
        &[
            &ctx.novel_files_since_graph.to_string(),
            &ctx.graphify_nudge_count.to_string(),
        ],
    ))
}

fn check_graphify_first(
    ctx: &DesignCtx,
    tool: &str,
    input: &Value,
    always: bool,
) -> Option<String> {
    if silent_without_graph(ctx, always)
        || ctx.graph_call_count > 0
        || ctx.oriented_earlier
        || ctx.source_files_read > 0
    {
        return None;
    }
    let inside = |p: &str| is_inside_cwd(&ctx.cwd, p);
    let mut words = string(input, "pattern").to_string();
    let (kind, target): (&str, String) = match tool {
        "Read" => {
            let t = pick_path(input, &["file_path", "path"])
                .filter(|t| inside(t) && is_source_file(t))?;
            ("Read", t.into())
        }
        "Grep" => {
            let p = pick_path(input, &["path"])
                .or_else(|| input.get("glob").and_then(Value::as_str))
                .unwrap_or(&ctx.cwd);
            ("Grep", inside(p).then(|| p.to_string())?)
        }
        "Bash" => {
            let first = bash_accesses(ctx, input).into_iter().next()?;
            let kind = if first.kind == Kind::Read {
                "Bash read"
            } else {
                "Bash search"
            };
            let target = first
                .files
                .into_iter()
                .next()
                .or_else(|| first.dirs.into_iter().next())
                .unwrap_or(first.segment);
            (kind, target)
        }
        "Glob" => {
            let path = pick_path(input, &["path"]).unwrap_or(&ctx.cwd);
            let pattern = string(input, "pattern");
            if !inside(path) && !inside(pattern) {
                return None;
            }
            let target = if pattern.is_empty() { path } else { pattern };
            ("Glob", target.into())
        }
        _ => return None,
    };
    // The name of the checkout is a place, and nothing to look for.
    if words.is_empty() && ![&ctx.cwd, &ctx.session_cwd].contains(&&target) {
        let name = basename(&target);
        words = match name.rfind('.') {
            Some(i) if i + 1 < name.len() => name.get(..i).unwrap_or(name).into(),
            _ => name.into(),
        };
    }
    static WORD: LazyLock<regex::Regex> = LazyLock::new(|| re(r"[\w-]{3,}"));
    let query = WORD
        .find_iter(&words)
        .map(|m| m.as_str())
        .max_by_key(|w| w.len())
        .unwrap_or("<what you are looking for>");
    Some(fill(
        texts::GRAPH_FIRST,
        &[kind, &truncate(&target, 80), &truncate(query, 40)],
    ))
}

fn check_advisor_reconsult(ctx: &DesignCtx, tool: &str, input: &Value) -> Option<String> {
    let verdict = ctx
        .advisor_verdict
        .as_deref()
        .filter(|v| !v.is_empty() && *v != "unparsed")?;
    if ctx.advisor_reconsult_deny_fired || !is_subagent_dispatch(tool) || !is_advisor(input) {
        return None;
    }
    Some(fill(texts::RECONSULT, &[verdict]))
}

/// The trigger label of an `Edit` or `Write` on a guarded path.
fn adr_target(ctx: &DesignCtx, tool: &str, input: &Value) -> Option<&'static str> {
    if tool != "Edit" && tool != "Write" {
        return None;
    }
    let target = pick_path(input, &["file_path", "path"])?;
    if is_exempt_from_adr_triggers(target) {
        return None;
    }
    match_adr_trigger(&ctx.cwd, target)
}

fn check_advisor_reject(ctx: &DesignCtx, tool: &str, input: &Value) -> Option<String> {
    if ctx.advisor_verdict.as_deref() != Some("reject") || ctx.advisor_reject_deny_fired {
        return None;
    }
    adr_target(ctx, tool, input).map(|label| fill(texts::ADVISOR_REJECT, &[label]))
}

fn check_advisor_on_adr(ctx: &DesignCtx, tool: &str, input: &Value) -> Option<String> {
    if ctx.advisor_call_count > 0 {
        return None;
    }
    adr_target(ctx, tool, input)
        .map(|label| fill(texts::ADVISOR_ADR, &[label, ADVISOR_SUBAGENT_TYPE]))
}

fn seals(diff: &ShipDiff) -> [String; 3] {
    [
        diff.files.len().to_string(),
        plural(diff.files.len()).to_string(),
        diff.changed_lines.to_string(),
    ]
}

/// What an open merge does to the count, for the refusal.
fn of_merge(merge: Option<&Merge>) -> String {
    match merge {
        Some(Merge::Own { line, left_out, .. }) if *left_out > 0 => fill(
            texts::SHIP_MERGE_OWN,
            &[
                line,
                &left_out.to_string(),
                plural(*left_out),
                if *left_out == 1 { "is" } else { "are" },
                line,
            ],
        ),
        Some(Merge::Full(why)) => fill(texts::SHIP_MERGE_FULL, &[why]),
        _ => String::new(),
    }
}

fn check_ship_review(
    ctx: &mut DesignCtx,
    tree: &Tree,
    facts: &SessionFacts,
    commit: Option<&Committing>,
    gate: &BuiltinGate,
    effects: &mut Vec<Effect>,
) -> Option<String> {
    let tool = "Bash";
    let commit = commit?;
    let diff = commit.reviewed()?;
    // A subagent's commit has no brake set: only a boundary path holds it.
    let holds = |boundary: bool| match gate.brake.as_deref() {
        Some("always") => true,
        Some("twice") => false,
        _ => boundary,
    };
    let mut unmet: Vec<_> = classify_ship_diff(diff)
        .into_iter()
        .filter(|n| !review_satisfied(tree, n.skill, &ctx.turn_id))
        .collect();
    if gate.stops() && !unmet.is_empty() {
        let project = ctx.spine_session.as_ref().map(|(p, _)| p.clone());
        let project = project.unwrap_or_else(|| slugify_work_dir(&ctx.cwd));
        let owed: Vec<String> = unmet.iter().map(|n| n.skill.name().into()).collect();
        let (gone, why) = if ctx.loaded.skills {
            let cwd = Path::new(&ctx.cwd);
            let gone =
                marvin_settings::brief::reviews_unavailable(facts.settings, &project, cwd, &owed);
            let why = not_installed(&gone);
            (gone, why)
        } else {
            (owed, NO_SKILLS.into())
        };
        if !gone.is_empty() {
            let why = format!("{why} The commit is on record as not reviewed.");
            let_go(ctx, "builtin:ship-review", &why, effects);
        }
        unmet.retain(|n| !gone.iter().any(|g| g == n.skill.name()));
    }
    if unmet.is_empty() {
        return None;
    }
    let denies = |ctx: &DesignCtx, skill| match skill {
        Review::PrReview => ctx.pr_review_denies,
        Review::SecurityAudit => ctx.security_audit_denies,
    };
    let deniable: Vec<_> = unmet
        .iter()
        .filter(|n| holds(n.boundary) || denies(ctx, n.skill) < BUILTIN_GATE_MAX_DENIES)
        .collect();
    let past_cap = deniable
        .iter()
        .any(|n| denies(ctx, n.skill) >= BUILTIN_GATE_MAX_DENIES);
    if deniable.is_empty() {
        let skills: Vec<&str> = unmet.iter().map(|n| n.skill.name()).collect();
        telemetry(
            effects,
            json!({"kind": "ship.review.bypass", "turnId": ctx.turn_id, "tool": tool,
                "skills": skills.join(","), "files": diff.files.len(),
                "changedLines": diff.changed_lines}),
        );
        bypassed(effects, "builtin:ship-review");
        return None;
    }
    for n in &deniable {
        match n.skill {
            Review::PrReview => ctx.pr_review_denies += 1,
            Review::SecurityAudit => ctx.security_audit_denies += 1,
        }
    }
    let calls: Vec<String> = deniable
        .iter()
        .map(|n| fill(texts::SHIP_CALL, &[n.skill.name(), &n.reason]))
        .collect();
    let names: Vec<String> = deniable
        .iter()
        .map(|n| format!("`{}`", n.skill.name()))
        .collect();
    let [files, s, lines] = seals(diff);
    let mut message = fill(
        texts::SHIP_DENY,
        &[
            &files,
            &s,
            &lines,
            &names.join(" and "),
            &calls.join("\n\n"),
        ],
    );
    message.push_str(&of_merge(commit.merge.as_ref()));
    // What holds a commit only through the rule's brake says nothing more here:
    // the words of the brake are added to every rule.
    message.push_str(if !deniable.iter().any(|n| n.boundary && holds(true)) {
        ""
    } else if past_cap {
        texts::SHIP_PAST_CAP
    } else {
        texts::SHIP_BOUNDARY
    });
    Some(message.trim_end().to_string())
}

fn check_ship_impact(
    ctx: &mut DesignCtx,
    tool: &str,
    commit: Option<&Committing>,
    always: bool,
    effects: &mut Vec<Effect>,
) -> Option<String> {
    if silent_without_graph(ctx, always) || tool != "Bash" || ctx.change_impact_call_count > 0 {
        return None;
    }
    let diff = commit?.diff.as_ref()?;
    if classify_ship_diff(diff).is_empty() {
        return None;
    }
    if always && let Some(why) = no_graph(ctx) {
        let_go(ctx, "builtin:ship-impact", why, effects);
        return None;
    }
    if !always && ctx.ship_impact_denies >= BUILTIN_GATE_MAX_DENIES {
        telemetry(
            effects,
            json!({"kind": "ship.impact.bypass", "turnId": ctx.turn_id, "tool": tool,
                "files": diff.files.len(), "changedLines": diff.changed_lines}),
        );
        bypassed(effects, "builtin:ship-impact");
        return None;
    }
    ctx.ship_impact_denies += 1;
    let [files, s, lines] = seals(diff);
    Some(fill(texts::IMPACT_DENY, &[&files, &s, &lines]))
}

fn check_numbered(
    ctx: &mut DesignCtx,
    tool: &str,
    commit: Option<&Committing>,
    effects: &mut Vec<Effect>,
) -> Option<String> {
    let commit = commit.filter(|c| tool == "Bash" && !c.added.is_empty())?;
    let collisions = find_collisions(&commit.added, &commit.elsewhere);
    if collisions.is_empty() {
        return None;
    }
    let kind = if ctx.numbered_denies >= 2 {
        "numbered.collision.bypass"
    } else {
        "numbered.collision.deny"
    };
    telemetry(
        effects,
        json!({"kind": kind, "turnId": ctx.turn_id, "tool": tool, "files": collisions.len()}),
    );
    if ctx.numbered_denies >= 2 {
        return None;
    }
    ctx.numbered_denies += 1;
    let lines: Vec<String> = collisions
        .iter()
        .map(|c| {
            let place = match c.theirs.place.as_str() {
                "HEAD" => texts::NUMBERED_HEAD.to_string(),
                MERGED => texts::NUMBERED_MERGED.to_string(),
                tree => fill(texts::NUMBERED_TREE, &[tree]),
            };
            fill(
                texts::NUMBERED_LINE,
                &[&c.mine, &c.theirs.path, &place, &c.suggestion],
            )
        })
        .collect();
    Some(fill(texts::NUMBERED_DENY, &[&lines.join("\n")]))
}

fn check_plan_spine(
    ctx: &DesignCtx,
    marks: &Marks,
    facts: &SessionFacts,
    tool: &str,
    commit: Option<&Committing>,
) -> Option<String> {
    let session = ctx.spine_session.as_ref().filter(|_| tool == "Bash")?;
    commit?;
    let st = marks.spine(session, |s| *s);
    let open = &facts.seeded_open;
    if st.commits == 0 || st.todo_since_commit || open.is_empty() {
        return None;
    }
    let shown = open.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
    Some(fill(
        texts::SPINE_DENY,
        &[
            &open.len().to_string(),
            plural(open.len()),
            &shown,
            if open.len() > 3 { "; …" } else { "" },
        ],
    ))
}

struct First {
    deny: Option<FirstDeny>,
    /// Skills it asks for that are not installed.
    gone: Vec<String>,
}

struct FirstDeny {
    message: String,
    names: Vec<String>,
    blocks: f64,
    strict: bool,
    profile: bool,
}

fn skill_calls(skills: &[String]) -> String {
    skills
        .iter()
        .map(|n| fill(texts::SKILL_CALL, &[n]))
        .collect::<Vec<_>>()
        .join(" and ")
}

fn words(n: usize) -> (&'static str, &'static str) {
    if n == 1 {
        ("a skill", "it says")
    } else {
        ("skills", "they say")
    }
}

fn profile_refusal(what: &str, items: &[Item]) -> String {
    let mut skills: Vec<String> = Vec::new();
    for i in items {
        if !skills.contains(&i.skill) {
            skills.push(i.skill.clone());
        }
    }
    let lines: Vec<String> = skills
        .iter()
        .map(|skill| {
            let list: Vec<&Item> = items.iter().filter(|i| i.skill == *skill).collect();
            let why = list
                .iter()
                .map(|i| profiles::describe(i))
                .collect::<Vec<_>>()
                .join(" and ");
            match list
                .iter()
                .find(|i| i.state == State::Stale)
                .and_then(|i| i.stale.as_ref())
            {
                Some((_, edit_at)) => fill(texts::PROFILE_STALE, &[skill, &clock(edit_at), &why]),
                None => fill(texts::PROFILE_MISSING, &[skill, &why]),
            }
        })
        .collect();
    let (noun, verb) = words(skills.len());
    fill(
        texts::PROFILE_DENY,
        &[what, noun, &lines.join("; "), &skill_calls(&skills), verb],
    )
}

fn check_skills_first(
    ctx: &DesignCtx,
    facts: &SessionFacts,
    tool: &str,
    input: &Value,
    commit: Option<&Committing>,
) -> Option<First> {
    let (pid, sid) = ctx.spine_session.as_ref()?;
    let mut rel = None;
    let what = if is_edit(tool) || tool == "MultiEdit" {
        let p = pick_path(input, &["file_path", "notebook_path", "path"])
            .filter(|p| is_inside_cwd(&ctx.session_cwd, p))?;
        let r = repo_relative(&ctx.session_cwd, p);
        let what = format!("{tool} on {r}");
        rel = Some(r);
        what
    } else if tool == "Bash" {
        commit?;
        "this commit".to_string()
    } else {
        return None;
    };
    let work_dir = Path::new(&ctx.cwd);
    let meta = facts.meta.as_ref()?;
    let first = skills_first_facts(facts.settings, meta, pid, work_dir);
    let snapshot = Snapshot(&facts.meta);
    let check = |at| profiles::check(facts.settings, &snapshot, pid, sid, work_dir, at);
    let sealed = commit.and_then(|c| c.diff.as_ref()).map(ShipDiff::names);
    let profile = match (&rel, &sealed) {
        (Some(r), _) if !r.starts_with(".marvin/") => check(At::First(r)),
        (None, Some(files)) if !files.is_empty() => check(At::Commit(files)),
        _ => None,
    };
    let mut gone: Vec<String> = Vec::new();
    let owed_first = first.iter().flat_map(|f| &f.gone);
    for n in owed_first.chain(profile.iter().flat_map(|p| &p.gone)) {
        if !gone.contains(n) {
            gone.push(n.clone());
        }
    }
    let first = first.filter(|f| !f.missing.is_empty());
    let profile = profile.filter(|p| !p.items.is_empty());
    if first.is_none() && profile.is_none() {
        return Some(First { deny: None, gone });
    }
    let strict =
        first.as_ref().is_some_and(|f| f.strict) || profile.as_ref().is_some_and(|p| p.strict);
    let mut parts = Vec::new();
    let mut names: Vec<String> = Vec::new();
    if let Some(f) = &first {
        let list: Vec<String> = f.missing.iter().map(|n| format!("`{n}`")).collect();
        let (noun, verb) = words(f.missing.len());
        parts.push(fill(
            texts::FIRST_DENY,
            &[
                noun,
                &what,
                &skill_calls(&f.missing),
                verb,
                &list.join(" and "),
            ],
        ));
        names.extend(f.missing.iter().cloned());
    }
    if let Some(p) = &profile {
        parts.push(profile_refusal(&what, &p.items));
        names.extend(p.items.iter().map(|i| i.skill.clone()));
    }
    let mut unique: Vec<String> = Vec::new();
    for n in names {
        if !unique.contains(&n) {
            unique.push(n);
        }
    }
    let tail = if strict { texts::FIRST_STRICT } else { "" };
    let deny = Some(FirstDeny {
        message: format!("{} {tail}", parts.join("\n\n")).trim_end().into(),
        names: unique,
        blocks: f64::max(
            first.as_ref().map_or(0.0, |f| f.blocks),
            profile.as_ref().map_or(0.0, |p| p.blocks),
        ),
        strict,
        profile: profile.is_some(),
    });
    Some(First { deny, gone })
}

/// The accepted rules. Returns the refusal and the rule that made it.
#[allow(clippy::too_many_arguments)]
fn check_practice(
    ctx: &mut DesignCtx,
    marks: &Marks,
    tree: &Tree,
    facts: &SessionFacts,
    tool: &str,
    input: &Value,
    commit: Option<&Committing>,
    effects: &mut Vec<Effect>,
) -> Option<marvin_practice::Said> {
    let project_id = slugify_work_dir(&ctx.cwd);
    let turn_id = ctx.turn_id.clone();
    let has_run = |skill: &str| has_skill_run(tree, &turn_id, skill);
    let diff = commit.and_then(|c| c.diff.as_ref());
    let commit_files = || diff.map(ShipDiff::names);
    let boundary_hit = || {
        diff.is_some_and(|d| {
            classify_ship_diff(d)
                .iter()
                .any(|n| n.skill == Review::SecurityAudit)
        })
    };
    let has_graph = ctx.has_graph;
    let graph_path = posix::join(&ctx.cwd, "graphify-out/graph.json");
    let areas = || {
        let env: Vec<(String, String)> = facts
            .settings
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        has_graph
            .then(|| marvin_graph::areas::discover(&marks.areas, &marks.graphs, &env, &graph_path))
            .flatten()
    };
    let rule_ctx = RuleCtx {
        project_id: &project_id,
        tool_name: tool,
        input,
        counters: [
            ("sourceFilesRead", f64::from(ctx.source_files_read)),
            ("graphCallCount", f64::from(ctx.graph_call_count)),
            (
                "novelFilesSinceGraph",
                f64::from(ctx.novel_files_since_graph),
            ),
            ("editedFiles", ctx.edited_files.len() as f64),
        ],
        has_skill_run: &has_run,
        boundary_hit: &boundary_hit,
        commit_files: &commit_files,
        areas: &areas,
        measure: ctx.mode == Mode::Measure,
    };
    let result = ctx.rules.evaluate(&rule_ctx, &mut ctx.spoken);
    let turn_id = &ctx.turn_id;
    for id in &result.bypassed {
        bypassed(effects, id);
        telemetry(
            effects,
            json!({"kind": "practice.rule.bypass", "turnId": turn_id, "tool": tool, "ruleId": id}),
        );
    }
    if let Some(deny) = &result.deny {
        fired(effects, &deny.rule_id);
        telemetry(
            effects,
            json!({"kind": "practice.rule.deny", "turnId": turn_id, "tool": tool,
                "ruleId": deny.rule_id}),
        );
    }
    for n in &result.nudges {
        fired(effects, &n.rule_id);
        telemetry(
            effects,
            json!({"kind": "practice.rule.nudge", "turnId": turn_id, "tool": tool,
                "ruleId": n.rule_id}),
        );
    }
    if !result.nudges.is_empty() {
        let nudges: Vec<String> = result
            .nudges
            .iter()
            .map(|n| fill(texts::PRACTICE_NUDGE, &[&n.rule_id, &n.message]))
            .collect();
        ctx.pending_practice_nudge = Some(nudges.join("\n\n"));
    }
    result.deny
}

/// A built-in gate's refusal at the tier its row sets: `prompt` is silent,
/// `nudge` leaves advice for the next allowed call. `true` means it fired.
fn apply_gate(
    ctx: &mut DesignCtx,
    id: &str,
    gate: &BuiltinGate,
    deny: String,
    effects: &mut Vec<Effect>,
) -> (bool, Option<String>) {
    if gate.tier == "prompt" {
        return (false, None);
    }
    fired(effects, id);
    if gate.tier == "nudge" {
        let message = gate.message.as_deref().unwrap_or(&deny);
        ctx.pending_practice_nudge = Some(fill(texts::GATE_ADVISORY, &[id, message]));
        return (true, None);
    }
    let message = gate.message.clone().filter(|m| !m.is_empty());
    if gate.always() {
        let message = message.unwrap_or(deny);
        return (true, Some(format!("{message}{}", every_time(lifts(id)))));
    }
    (true, Some(message.unwrap_or(deny)))
}

fn cap(gate: &BuiltinGate) -> u32 {
    if gate.always() {
        u32::MAX
    } else if gate.tier == "deny" {
        BUILTIN_GATE_MAX_DENIES
    } else {
        1
    }
}

struct Call<'a> {
    tool: &'a str,
    input: &'a Value,
    agent: bool,
    background: bool,
}

/// Every rule against one call, first refusal wins.
async fn run_design_hooks(
    ctx: &mut DesignCtx,
    marks: &Marks,
    tree: &Tree,
    facts: &SessionFacts<'_>,
    call: &Call<'_>,
    commit: Option<&Committing>,
    effects: &mut Vec<Effect>,
) -> Option<String> {
    let &Call {
        tool,
        input,
        agent,
        background,
    } = call;
    let mode = ctx.mode;
    if mode == Mode::Off {
        return None;
    }
    let measure = mode == Mode::Measure;
    let turn_id = ctx.turn_id.clone();

    if !background && let Some(deny) = check_search_without_path(tool, input) {
        if measure {
            let command = js::slice_to(string(input, "command"), 200);
            telemetry(
                effects,
                json!({"kind": "search.stdin.measured", "turnId": turn_id, "command": command}),
            );
        } else if ctx.search_stdin_denies >= BUILTIN_GATE_MAX_DENIES {
            telemetry(
                effects,
                json!({"kind": "search.stdin.bypass", "turnId": turn_id,
                    "denies": ctx.search_stdin_denies}),
            );
        } else {
            ctx.search_stdin_denies += 1;
            return Some(deny);
        }
    }

    let graphify_gate = ctx.gate_for("builtin:graphify-first", agent);
    let drift_gate = ctx.gate_for("builtin:graph-drift-deny", agent);
    let graphify_deny = if graphify_gate.off {
        None
    } else {
        check_graphify_first(ctx, tool, input, graphify_gate.always())
    };
    let drift_deny = if drift_gate.off {
        None
    } else {
        check_graph_drift_deny(ctx, tool, input, drift_gate.always())
    };

    if let Some(deny) = drift_deny {
        if measure {
            telemetry(
                effects,
                json!({"kind": "graph.drift.deny.measured", "turnId": turn_id, "tool": tool,
                    "novelFilesSinceGraph": ctx.novel_files_since_graph,
                    "graphCallCount": ctx.graph_call_count}),
            );
        } else if drift_gate.always()
            && let Some(why) = no_graph(ctx)
        {
            let_go(ctx, "builtin:graph-drift-deny", why, effects);
        } else if let (_, Some(out)) =
            apply_gate(ctx, "builtin:graph-drift-deny", &drift_gate, deny, effects)
        {
            return Some(out);
        }
    }

    let graphify_denied = graphify_deny.is_some();
    if let Some(deny) = graphify_deny
        && !measure
    {
        if graphify_gate.always()
            && let Some(why) = no_graph(ctx)
        {
            let_go(ctx, "builtin:graphify-first", why, effects);
        } else if ctx.graphify_denies >= cap(&graphify_gate) {
            if graphify_gate.tier == "deny" {
                telemetry(
                    effects,
                    json!({"kind": "graph.first.bypass", "turnId": turn_id, "tool": tool,
                        "denies": ctx.graphify_denies}),
                );
                bypassed(effects, "builtin:graphify-first");
            }
        } else {
            let (did, out) =
                apply_gate(ctx, "builtin:graphify-first", &graphify_gate, deny, effects);
            if did {
                ctx.graphify_hook_fired = true;
                ctx.graphify_denies += 1;
            }
            if out.is_some() {
                return out;
            }
        }
    }

    let pointer_gate = ctx.gate("builtin:graph-pointer");
    let pointer_deny = if pointer_gate.off || graphify_denied {
        None
    } else {
        check_graph_pointer(ctx, tool, input)
    };
    if let Some(deny) = pointer_deny {
        let kind = if measure {
            "graph.pointer.measured".to_string()
        } else {
            format!("graph.pointer.{}", pointer_gate.tier)
        };
        let command = js::slice_to(string(input, "command"), 200);
        telemetry(
            effects,
            json!({"kind": kind, "turnId": turn_id, "tool": tool,
                "graphCallCount": ctx.graph_call_count, "command": command}),
        );
        if !measure {
            let id = "builtin:graph-pointer";
            let strict = pointer_gate.tier == "deny";
            let nudge = pointer_gate.tier == "nudge";
            if strict && ctx.graph_pointer_denies >= BUILTIN_GATE_MAX_DENIES {
                telemetry(
                    effects,
                    json!({"kind": "graph.pointer.bypass", "turnId": turn_id,
                        "denies": ctx.graph_pointer_denies}),
                );
                bypassed(effects, id);
            } else if !nudge || !ctx.spoken.nudges.contains(id) {
                let (did, out) = apply_gate(ctx, id, &pointer_gate, deny, effects);
                if did {
                    if strict {
                        ctx.graph_pointer_denies += 1;
                    } else {
                        ctx.spoken.nudges.insert(id.into());
                    }
                }
                if out.is_some() {
                    return out;
                }
            }
        }
    }

    // Only ever a note, whatever the tier of the rule.
    if !pointer_gate.off
        && pointer_gate.tier != "prompt"
        && let Some(note) = check_document_read(ctx, marks, tool, input)
    {
        telemetry(
            effects,
            json!({"kind": "graph.document.note", "turnId": turn_id, "tool": tool}),
        );
        if !measure {
            let note = fill(texts::GATE_ADVISORY, &["builtin:graph-pointer", &note]);
            ctx.pending_practice_nudge = Some(match ctx.pending_practice_nudge.take() {
                Some(other) => format!("{other}\n\n{note}"),
                None => note,
            });
        }
    }

    let verdict_gate = ctx.gate("builtin:advisor-verdict");
    let heard = |deny: Option<String>| deny.filter(|_| !verdict_gate.off);
    if let Some(deny) = heard(check_advisor_reconsult(ctx, tool, input)) {
        if measure {
            telemetry(
                effects,
                json!({"kind": "advisor.reconsult.deny.measured", "turnId": turn_id, "tool": tool}),
            );
        } else {
            ctx.advisor_reconsult_deny_fired = true;
            let (_, out) = apply_gate(ctx, "builtin:advisor-verdict", &verdict_gate, deny, effects);
            if out.is_some() {
                return out;
            }
        }
    }

    if let Some(deny) = heard(check_advisor_reject(ctx, tool, input)) {
        if measure {
            telemetry(
                effects,
                json!({"kind": "advisor.reject.deny.measured", "turnId": turn_id, "tool": tool}),
            );
        } else {
            ctx.advisor_reject_deny_fired = true;
            let (_, out) = apply_gate(ctx, "builtin:advisor-verdict", &verdict_gate, deny, effects);
            if out.is_some() {
                return out;
            }
        }
    }

    let advisor_gate = ctx.gate_for("builtin:advisor-on-adr", agent);
    let advisor_deny = if advisor_gate.off {
        None
    } else {
        check_advisor_on_adr(ctx, tool, input)
    };
    if let Some(deny) = advisor_deny
        && !measure
    {
        if advisor_gate.always() && !ctx.loaded.advisor {
            let_go(ctx, "builtin:advisor-on-adr", NO_ADVISOR, effects);
        } else if ctx.advisor_adr_denies >= cap(&advisor_gate) {
            if advisor_gate.tier == "deny" {
                telemetry(
                    effects,
                    json!({"kind": "advisor.adr.bypass", "turnId": turn_id, "tool": tool,
                        "denies": ctx.advisor_adr_denies}),
                );
                bypassed(effects, "builtin:advisor-on-adr");
            }
        } else {
            let (did, out) =
                apply_gate(ctx, "builtin:advisor-on-adr", &advisor_gate, deny, effects);
            if did {
                if let Some(path) = pick_path(input, &["file_path", "path"]) {
                    ctx.advisor_hook_fired_for_paths.insert(path.into());
                }
                ctx.advisor_adr_denies += 1;
            }
            if out.is_some() {
                return out;
            }
        }
    }

    let ship_gate = ctx.gate_for("builtin:ship-review", agent);
    let impact_gate = ctx.gate_for("builtin:ship-impact", agent);
    // Both are asked, so both count their refusal.
    let review = if ship_gate.off || tool != "Bash" {
        None
    } else {
        check_ship_review(ctx, tree, facts, commit, &ship_gate, effects)
    };
    let impact = if impact_gate.off {
        None
    } else {
        check_ship_impact(ctx, tool, commit, impact_gate.always(), effects)
    };
    if measure && (review.is_some() || impact.is_some()) {
        telemetry(
            effects,
            json!({"kind": "ship.review.deny.measured", "turnId": turn_id, "tool": tool}),
        );
    } else {
        let alike = (&ship_gate.tier, &ship_gate.message, ship_gate.off)
            == (&impact_gate.tier, &impact_gate.message, impact_gate.off);
        let both = review.is_some() && impact.is_some();
        let refusals = match (review, impact) {
            // Where both work alike they speak as one.
            (Some(a), Some(b)) if alike => {
                vec![("builtin:ship-review", &ship_gate, format!("{a}\n\n{b}"))]
            }
            (a, b) => {
                let a = a.map(|a| ("builtin:ship-review", &ship_gate, a));
                let b = b.map(|b| ("builtin:ship-impact", &impact_gate, b));
                a.into_iter().chain(b).collect()
            }
        };
        let one = refusals.len() == 1;
        let mut said = Vec::new();
        for (id, gate, deny) in refusals {
            let (did, out) = apply_gate(ctx, id, gate, deny, effects);
            if did && one && both {
                fired(effects, "builtin:ship-impact");
            }
            said.extend(out);
        }
        if !said.is_empty() {
            return Some(said.join("\n\n"));
        }
    }

    if let Some(deny) = check_numbered(ctx, tool, commit, effects) {
        return Some(deny);
    }

    let spine_gate = ctx.gate_for("builtin:plan-spine", agent);
    let spine_deny = if spine_gate.off {
        None
    } else {
        check_plan_spine(ctx, marks, facts, tool, commit)
    };
    if let Some(deny) = spine_deny {
        let strict = spine_gate.tier == "deny";
        if measure {
            telemetry(
                effects,
                json!({"kind": "plan.spine.deny.measured", "turnId": turn_id, "tool": tool}),
            );
        } else if spine_gate.always() && !ctx.loaded.task_list {
            let_go(ctx, "builtin:plan-spine", NO_TASK_LIST, effects);
        } else if strict && ctx.plan_spine_denies >= cap(&spine_gate) {
            telemetry(
                effects,
                json!({"kind": "plan.spine.bypass", "turnId": turn_id,
                    "denies": ctx.plan_spine_denies}),
            );
            bypassed(effects, "builtin:plan-spine");
        } else {
            telemetry(
                effects,
                json!({"kind": "plan.spine.deny", "turnId": turn_id, "tool": tool}),
            );
            let (did, out) = apply_gate(ctx, "builtin:plan-spine", &spine_gate, deny, effects);
            if did && strict {
                ctx.plan_spine_denies += 1;
            }
            if out.is_some() {
                return out;
            }
        }
    }

    let first_gate = ctx.gate("builtin:skills-first");
    let first = if first_gate.off || first_gate.tier == "prompt" || agent {
        None
    } else {
        check_skills_first(ctx, facts, tool, input, commit)
    };
    if let Some(first) = &first
        && !first.gone.is_empty()
        && first_gate.stops()
        && !measure
    {
        let why = not_installed(&first.gone);
        let_go(ctx, "builtin:skills-first", &why, effects);
    }
    let mut first = first.and_then(|f| f.deny);
    if first.is_some() && !ctx.loaded.skills && first_gate.stops() && !measure {
        let_go(ctx, "builtin:skills-first", NO_SKILLS, effects);
        first = None;
    }
    if let Some(first) = first {
        let names = first.names.join(",");
        let strict = first_gate.tier == "deny";
        let brake = f64::from(cap(&first_gate));
        if measure {
            telemetry(
                effects,
                json!({"kind": "skills.first.measured", "turnId": turn_id, "tool": tool,
                    "skills": names}),
            );
        } else if !(first.strict && strict) && first.blocks >= brake {
            if strict {
                telemetry(
                    effects,
                    json!({"kind": "skills.first.bypass", "turnId": turn_id, "tool": tool,
                        "skills": names, "denies": crate::util::number(first.blocks)}),
                );
                bypassed(effects, "builtin:skills-first");
            }
        } else {
            let (did, out) = apply_gate(
                ctx,
                "builtin:skills-first",
                &first_gate,
                first.message,
                effects,
            );
            if did {
                effects.push(Effect::SkillsFirstBlock);
                if first.profile {
                    effects.push(Effect::ProfileBlock);
                }
                telemetry(
                    effects,
                    json!({"kind": "skills.first.block", "turnId": turn_id, "tool": tool,
                        "skills": names, "tier": first_gate.tier}),
                );
            }
            if out.is_some() {
                return out;
            }
        }
    }

    let said = check_practice(ctx, marks, tree, facts, tool, input, commit, effects)?;
    if measure {
        telemetry(
            effects,
            json!({"kind": "practice.rule.deny.measured", "turnId": turn_id, "tool": tool,
                "ruleId": said.rule_id}),
        );
        return None;
    }
    let from = if said.written {
        texts::PRACTICE_OWN
    } else {
        texts::PRACTICE_FOUND
    };
    let lifts = if said.skills.is_empty() {
        texts::PRACTICE_ASK.to_string()
    } else {
        let skills: Vec<String> = said.skills.iter().map(|s| format!("`{s}`")).collect();
        fill(texts::PRACTICE_SKILLS, &[&skills.join(" or ")])
    };
    Some(fill(
        texts::PRACTICE_DENY,
        &[&said.message, &said.rule_id, from, &lifts],
    ))
}

fn check_search_without_path(tool: &str, input: &Value) -> Option<String> {
    if tool != "Bash" {
        return None;
    }
    let mut hits = searches_without_path(string(input, "command"));
    let mut seen = std::collections::HashSet::new();
    hits.retain(|h| seen.insert(h.clone()));
    (!hits.is_empty()).then(|| fill(texts::SEARCH_STDIN, &[&hits.join("/")]))
}

/// `git grep` gets `-I`, so that a match in a binary does not flood the result.
pub(crate) fn add_binary_skip_to_git_grep(tool: &str, input: &Value) -> Option<Value> {
    static HEAD: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        let ws = js::WS;
        let nws = format!("[^{}", ws.trim_start_matches('['));
        fancy(&format!(
            r#"^({ws}*git(?:{ws}+-C{ws}+(?:"[^"]*"|'[^']*'|{nws}+))?{ws}+grep)(?={ws}|$)"#
        ))
    });
    static END: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"{}*(?:\||;|&&|>|<|\n)", js::WS)));
    static SKIPS: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-[A-Za-z]*[Ia][A-Za-z]*$"));
    if tool != "Bash" {
        return None;
    }
    let command = input.get("command").and_then(Value::as_str)?;
    let head = HEAD.captures(command).ok().flatten()?.get(1)?;
    let rest = command.get(head.end()..).unwrap_or_default();
    let segment = END.splitn(rest, 2).next().unwrap_or_default();
    for token in segment.split(js::is_ws) {
        if token == "--" {
            break;
        }
        if token == "--text" || SKIPS.is_match(token) {
            return None;
        }
    }
    let mut out = input.clone();
    out.as_object_mut()?.insert(
        "command".into(),
        format!("{} -I{rest}", head.as_str()).into(),
    );
    Some(out)
}

/// A bare name of one of the project's own skills gets its plugin's prefix.
pub(crate) fn rewrite_project_skill_name(cwd: &str, tool: &str, input: &Value) -> Option<Value> {
    if tool != "Skill" {
        return None;
    }
    let raw = js::trim(string(input, "skill"));
    if raw.is_empty() || raw.contains([':', '/']) {
        return None;
    }
    let skill = posix::join(cwd, &format!(".marvin/skills/{raw}/SKILL.md"));
    if !Path::new(&skill).exists() {
        return None;
    }
    let mut out = input.clone();
    out.as_object_mut()?.insert(
        "skill".into(),
        format!("{MARVIN_SKILLS_PLUGIN}:{raw}").into(),
    );
    Some(out)
}

pub(crate) fn normalise_command(command: &str) -> String {
    js::trim(&js::collapse_ws(command)).to_string()
}

pub(crate) fn note_bash_failure(ctx: &mut DesignCtx, tool: &str, input: &Value) {
    if tool != "Bash" && tool != BACKGROUND_JOB_TOOL {
        return;
    }
    let command = normalise_command(string(input, "command"));
    if !command.is_empty() {
        *ctx.failed_bash.entry(command).or_insert(0) += 1;
    }
}

fn check_command_retry(ctx: &mut DesignCtx, tool: &str, input: &Value) -> Option<String> {
    if tool != "Bash" {
        return None;
    }
    let command = normalise_command(string(input, "command"));
    let failures = ctx.failed_bash.get(&command).copied().unwrap_or(0);
    if command.is_empty() || failures == 0 || !ctx.retry_nudged.insert(command) {
        return None;
    }
    let times = if failures == 1 {
        "once".to_string()
    } else {
        format!("{failures} times")
    };
    Some(fill(texts::RETRY_NUDGE, &[&times]))
}

fn specific(fields: &[(&str, Value)]) -> Value {
    let mut inner = Map::new();
    inner.insert("hookEventName".into(), "PreToolUse".into());
    for (key, value) in fields {
        inner.insert((*key).into(), value.clone());
    }
    let mut out = Map::new();
    out.insert("hookSpecificOutput".into(), Value::Object(inner));
    Value::Object(out)
}

pub(crate) fn deny_output(reason: &str) -> Value {
    specific(&[
        ("permissionDecision", "deny".into()),
        ("permissionDecisionReason", reason.into()),
    ])
}

/// The call as the rules see it: a background job, `Monitor` and `PowerShell`
/// are shell calls.
fn as_seen(raw_tool: &str, raw_input: &Value) -> (String, Value) {
    match bash_search::as_shell_call(raw_tool, raw_input) {
        Some(shell) => (
            "Bash".into(),
            json!({"command": shell.command, "description": shell.description}),
        ),
        None => (raw_tool.into(), raw_input.clone()),
    }
}

fn object_input(input: &Value) -> Value {
    input
        .get("tool_input")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()))
}

#[allow(clippy::too_many_arguments)] // one hook event, taken apart once
async fn decide(
    ctx: &mut DesignCtx,
    marks: &Marks,
    tree: &mut Tree,
    facts: &SessionFacts<'_>,
    event: &Value,
    raw_input: &Value,
    commit: Option<&Committing>,
    effects: &mut Vec<Effect>,
) -> Value {
    let raw_tool = string(event, "tool_name");
    let turn_id = ctx.turn_id.clone();
    let agent = string(event, "agent_id");
    if !agent.is_empty() {
        let agent_type = event.get("agent_type").cloned().unwrap_or(Value::Null);
        telemetry(
            effects,
            json!({"kind": "hook.subagent", "turnId": turn_id, "tool": raw_tool,
                "agentId": agent, "agentType": agent_type}),
        );
    }
    let (tool, input) = as_seen(raw_tool, raw_input);
    if let Some(reason) = commit.and_then(|c| c.skipped.as_deref()) {
        telemetry(
            effects,
            json!({"kind": "commit.check.skipped", "turnId": turn_id, "reason": reason}),
        );
    }
    let call = Call {
        tool: &tool,
        input: &input,
        agent: !agent.is_empty(),
        background: raw_tool == BACKGROUND_JOB_TOOL,
    };
    if let Some(deny) = run_design_hooks(ctx, marks, tree, facts, &call, commit, effects).await {
        let rule = deny.split(':').next().unwrap_or_default().to_string();
        effects.push(Effect::Audit {
            tool: raw_tool.into(),
            reason: format!("design-hook deny: {rule}"),
            input: input.clone(),
            tool_use_id: event
                .get("tool_use_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .into(),
        });
        telemetry(
            effects,
            json!({"kind": "designhook.deny", "turnId": turn_id, "tool": raw_tool,
                "graphCallCount": ctx.graph_call_count,
                "sourceFilesRead": ctx.source_files_read,
                "advisorCallCount": ctx.advisor_call_count, "rule": rule}),
        );
        let retry = if ctx.gate("builtin:command-retry").off {
            None
        } else {
            check_command_retry(ctx, &tool, &input)
        };
        return deny_output(&match retry {
            Some(retry) => format!("{retry}\n\n{deny}"),
            None => deny,
        });
    }
    let enforce = ctx.mode == Mode::Enforce;
    let drift = if enforce && !ctx.gate("builtin:graph-drift-deny").off {
        check_graph_drift(ctx, &tool, &input)
    } else {
        None
    };
    let retry = if enforce && !ctx.gate("builtin:command-retry").off {
        check_command_retry(ctx, &tool, &input)
    } else {
        None
    };
    record(ctx, marks, tree, &tool, &input, commit, effects);
    let mut advice = std::mem::take(&mut ctx.notes);
    advice.extend(ctx.pending_practice_nudge.take().filter(|a| !a.is_empty()));
    if !advice.is_empty() {
        return specific(&[("additionalContext", advice.join("\n\n").into())]);
    }
    if let Some(advice) = retry {
        telemetry(
            effects,
            json!({"kind": "command.retry.nudge", "turnId": turn_id, "tool": raw_tool,
                "graphCallCount": ctx.graph_call_count}),
        );
        return specific(&[("additionalContext", advice.into())]);
    }
    if let Some(advice) = drift {
        telemetry(
            effects,
            json!({"kind": "graph.drift.nudge", "turnId": turn_id, "tool": raw_tool,
                "novelFilesSinceGraph": ctx.novel_files_since_graph,
                "nudgeCount": ctx.graphify_nudge_count,
                "graphCallCount": ctx.graph_call_count}),
        );
        return specific(&[("additionalContext", advice.into())]);
    }
    Value::Object(Map::new())
}

/// The `PreToolUse` hook: rules, then the two input rewrites.
pub(crate) async fn pre(
    ctx: &mut DesignCtx,
    marks: &Marks,
    facts: &SessionFacts<'_>,
    event: &Value,
) -> (Value, Vec<Effect>) {
    let mut effects = Vec::new();
    if string(event, "hook_event_name") != "PreToolUse" {
        return (Value::Object(Map::new()), effects);
    }
    let raw_tool = string(event, "tool_name");
    let raw_input = object_input(event);
    let skill = rewrite_project_skill_name(&ctx.cwd, raw_tool, &raw_input);
    if let Some(skill) = &skill {
        let from = raw_input.get("skill").cloned().unwrap_or(Value::Null);
        telemetry(
            &mut effects,
            json!({"kind": "skill.name.rewritten", "turnId": ctx.turn_id, "from": from,
                "to": skill.get("skill")}),
        );
    }
    let decided_on = skill.as_ref().unwrap_or(&raw_input);
    let (tool, input) = as_seen(raw_tool, decided_on);
    // All the waiting on git happens before the checkout is locked, so another
    // tab on it goes on meanwhile.
    let commit = match commit_of(&tool, &input) {
        Some(parsed) => {
            let command = string(&input, "command");
            let line = line_of(facts.meta.as_ref());
            Some(read_commit(marks, ctx, &parsed, command, line).await)
        }
        None => None,
    };
    let lock = marks.tree(&ctx.session_cwd);
    let mut tree = lock.lock().await;
    let before = (tool == "Bash")
        .then(|| Before::of(ctx, &tree, &Snapshot(&facts.meta)))
        .flatten();
    let mut out = decide(
        ctx,
        marks,
        &mut tree,
        facts,
        event,
        decided_on,
        commit.as_ref(),
        &mut effects,
    )
    .await;
    drop(tree);
    if let Some(before) = before {
        ctx.shell_calls
            .insert(string(event, "tool_use_id").to_string(), before);
    }
    let grep = if ctx.mode == Mode::Off {
        None
    } else {
        add_binary_skip_to_git_grep(raw_tool, &raw_input)
    };
    let was_grep = grep.is_some();
    let Some(rewritten) = skill.or(grep) else {
        return (out, effects);
    };
    let held = out.get("hookSpecificOutput");
    let decision = held
        .and_then(|h| h.get("permissionDecision"))
        .and_then(Value::as_str);
    if matches!(decision, Some("deny" | "ask" | "defer")) {
        return (out, effects);
    }
    if was_grep {
        telemetry(
            &mut effects,
            json!({"kind": "git.grep.binary-skip", "turnId": ctx.turn_id, "tool": raw_tool}),
        );
    }
    if let Some(map) = out.as_object_mut() {
        let inner = map
            .entry("hookSpecificOutput")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(inner) = inner.as_object_mut() {
            inner.insert("hookEventName".into(), "PreToolUse".into());
            inner.insert("updatedInput".into(), rewritten);
        }
    }
    (out, effects)
}

/// `recordAllowedTool` for a call the runner makes itself (the orientation
/// query before the first turn).
pub(crate) async fn record_outside(
    ctx: &mut DesignCtx,
    marks: &Marks,
    tool: &str,
    input: &Value,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let commit = match commit_of(tool, input) {
        Some(parsed) => {
            let reads = Reads::plain(&marks.git);
            let diff = collect_commit_diff(reads, &ctx.session_cwd, &parsed).await;
            Some(Committing {
                diff: diff.unwrap_or(None),
                ..Committing::default()
            })
        }
        None => None,
    };
    let lock = marks.tree(&ctx.session_cwd);
    let mut tree = lock.lock().await;
    record(
        ctx,
        marks,
        &mut tree,
        tool,
        input,
        commit.as_ref(),
        &mut effects,
    );
    effects
}

/// A failed call, as the retry advice counts it.
pub(crate) fn failed(ctx: &mut DesignCtx, event: &Value) {
    note_bash_failure(ctx, string(event, "tool_name"), &object_input(event));
}

/// The files a graph answer names, kept for the pointer rule.
pub(crate) fn note_graph_result(ctx: &mut DesignCtx, tool: &str, response: &Value) {
    if tool != "LSP" && !marvin_practice::asks_the_graph(tool) {
        return;
    }
    fn walk<'a>(v: &'a Value, depth: u32, texts: &mut Vec<&'a str>) {
        if depth > 6 || texts.len() > 200 {
            return;
        }
        match v {
            Value::String(s) => texts.push(s),
            Value::Array(list) => list.iter().for_each(|x| walk(x, depth + 1, texts)),
            Value::Object(map) => map.values().for_each(|x| walk(x, depth + 1, texts)),
            _ => {}
        }
    }
    // A path ends where no path character follows, so whole runs of them are
    // the only candidates.
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(
            r"^(?:/|\.{0,2}/)?(?:[0-9A-Za-z_@.+-]+/)*[0-9A-Za-z_@.+-]+\.(?:tsx?|jsx?|mjs|cjs|swift|py|go|rs|java|kt|kts|rb|exs?|cs|cc|cpp|cxx|c|h|hh|hpp|hxx|m|mm)$",
        )
    });
    let in_path = |c: char| c.is_ascii_alphanumeric() || "_@.+-/".contains(c);
    let before = |c: char| js::is_ws(c) || "(·:,[`'\"=".contains(c);
    let after = |c: char| js::is_ws(c) || "):,]`'\"#".contains(c);
    let mut texts = Vec::new();
    walk(response, 0, &mut texts);
    for text in texts {
        let mut previous = None;
        let mut start = None;
        for (i, c) in text
            .char_indices()
            .map(|(i, c)| (i, Some(c)))
            .chain([(text.len(), None)])
        {
            if c.is_some_and(in_path) {
                if start.is_none() {
                    start = Some((i, previous));
                }
            } else if let Some((from, lead)) = start.take()
                && lead.is_none_or(before)
                && c.is_none_or(after)
                && let Some(run) = text.get(from..i)
                && PATH.is_match(run)
                && !run.contains("node_modules/")
            {
                ctx.graph_pointers.insert(repo_relative(&ctx.cwd, run));
                if ctx.graph_pointers.len() > 2000 {
                    return;
                }
            }
            previous = c;
        }
    }
}

/// The turn's graph summary for the telemetry log, when there is one.
pub fn turn_summary(ctx: &DesignCtx) -> Option<Value> {
    if !ctx.has_graph && ctx.source_files_read == 0 && ctx.graph_call_count == 0 {
        return None;
    }
    let explore = ctx.drift_charges.saturating_sub(ctx.drift_refunds);
    let ratio = (ctx.graph_call_count > 0).then(|| {
        let tenths = f64::from(explore) / f64::from(ctx.graph_call_count) * 10.0;
        crate::util::number(tenths.round() / 10.0)
    });
    Some(
        json!({"kind": "graph.turn.summary", "turnId": ctx.turn_id, "hasGraph": ctx.has_graph,
        "graphCalls": ctx.graph_call_count, "driftOps": ctx.source_files_read,
        "driftCharges": ctx.drift_charges, "implRefunds": ctx.drift_refunds,
        "exploreOps": explore, "exploreRatio": ratio,
        "novelFilesAtEnd": ctx.novel_files_since_graph, "nudges": ctx.graphify_nudge_count,
        "denied": ctx.graphify_hook_fired}),
    )
}
