//! Answers for a graph too large to parse here, from graphify's terse lookups,
//! each in its own short-lived process.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use marvin_base::{js, json};
use marvin_files::collate;
use regex::Regex;
use serde_json::Value;

use crate::Graph;
use crate::callers;
use crate::exec::{self, Kind, Run};
use crate::graphify::MISSING_HINT;
use crate::impact::{ExternalCaller, Impact, lines_in_order, sorted_files};
use crate::path::relative;
use crate::steps;
use crate::text::{self, is_test_path};

pub const TERSE_TIMEOUT: Duration = Duration::from_secs(30);
const TERSE_MAX_BUFFER: usize = 8 * 1024 * 1024;
/// Each lookup loads the whole graph: never more than this at once.
pub const TERSE_MAX_CONCURRENT: usize = 3;

pub const IMPACT_MAX_FILES: usize = 30;
pub const IMPACT_MAX_SYMBOLS: usize = 80;
pub const IMPACT_DEADLINE: Duration = Duration::from_secs(75);
const CALLERS_PER_SYMBOL: usize = 40;
const MENTIONS_SHOWN: usize = 20;

#[derive(Debug, Clone, Default)]
pub struct TerseRun {
    /// Nothing when the process did not run to an exit.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    /// The message and whether there was no such program.
    pub spawn_error: Option<(String, bool)>,
}

impl Graph {
    /// One `graphify <args>` in `cwd`; stdout survives a non-zero exit.
    pub async fn run_terse(&self, args: &[String], cwd: &str) -> TerseRun {
        let waiting = steps::time("wait-for-graphify");
        let _slot = self.terse_slots.acquire().await;
        drop(waiting);
        let bin = self.graphify_bin().await;
        let env = self.graphify_env();
        let run = exec::run(Run {
            cwd: Some(cwd),
            timeout: TERSE_TIMEOUT,
            max_buffer: TERSE_MAX_BUFFER,
            ..Run::new(&bin, args, &env)
        });
        match run.await {
            Ok(out) => TerseRun {
                code: Some(0),
                stdout: out.stdout,
                stderr: out.stderr,
                ..TerseRun::default()
            },
            Err(f) => {
                let timed_out = f.kind == Kind::TimedOut;
                TerseRun {
                    code: f.code,
                    timed_out,
                    spawn_error: (f.code.is_none() && !timed_out)
                        .then(|| (f.message.clone(), f.missing())),
                    stdout: f.out.stdout,
                    stderr: f.out.stderr,
                }
            }
        }
    }
}

impl TerseRun {
    /// `file:name` when an ambiguous name has only one definition with a place.
    pub fn only_definition(&self) -> Option<String> {
        let amb = parse_ambiguity(said(self))?;
        match located(&amb)[..] {
            [file] => Some(format!("{file}:{}", amb.name)),
            _ => None,
        }
    }
}

/// The exit-3 and exit-4 listings are on stderr from graphify 0.9.129.
fn said(r: &TerseRun) -> &str {
    if js::trim(&r.stdout).is_empty() {
        &r.stderr
    } else {
        &r.stdout
    }
}

fn failure_text(what: &str, r: &TerseRun) -> String {
    if r.timed_out {
        return format!("{what} timed out after {} s.", TERSE_TIMEOUT.as_secs());
    }
    if r.spawn_error.as_ref().is_some_and(|e| e.1) {
        return format!("{what} failed: graphify not found.\n\n{MISSING_HINT}");
    }
    let said = [js::trim(&r.stderr), js::trim(&r.stdout)]
        .into_iter()
        .find(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match r.code {
            None => "did not start".into(),
            Some(code) => format!("exit {code}"),
        });
    format!("{what} failed: {}", js::slice_to(&said, 600))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub file: String,
    /// `"L68"`.
    pub line: String,
    pub label: String,
    /// 1 is a direct caller; deeper hops are indented.
    pub hop: usize,
}

fn row_re() -> Option<&'static Regex> {
    static RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        let ws = js::WS;
        let not_ws = js::WS.replacen('[', "[^", 1);
        Regex::new(&format!(
            r"^({ws}*)({not_ws}+?):([0-9]+)(?:{ws}+({dot}*))?$",
            dot = js::DOT
        ))
        .ok()
    });
    RE.as_ref()
}

/// `file:line  label` rows, and the `rg …` cross-check line that may follow.
pub fn parse_callers(stdout: &str) -> (Vec<Row>, Option<String>) {
    let mut raw: Vec<(usize, &str, &str, &str)> = Vec::new();
    let mut cross_check = None;
    for text in stdout.split('\n') {
        if js::trim(text).is_empty() {
            continue;
        }
        if text
            .strip_prefix("rg")
            .is_some_and(|r| r.starts_with(js::is_ws))
        {
            cross_check = Some(js::trim(text).to_string());
            break;
        }
        let Some(m) = row_re().and_then(|re| re.captures(text)) else {
            continue;
        };
        let part = |i: usize| m.get(i).map_or("", |m| m.as_str());
        raw.push((js::len(part(1)), part(2), part(3), js::trim(part(4))));
    }
    let mut levels: Vec<usize> = raw.iter().map(|r| r.0).collect();
    levels.sort_unstable();
    levels.dedup();
    let rows = raw
        .into_iter()
        .map(|(indent, file, line, label)| Row {
            file: file.to_string(),
            line: format!("L{line}"),
            label: if label.is_empty() {
                "(unnamed)".into()
            } else {
                label.to_string()
            },
            hop: levels.binary_search(&indent).map_or(1, |i| i + 1),
        })
        .collect();
    (rows, cross_check)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ambiguity {
    pub name: String,
    pub count: f64,
    pub candidates: Vec<String>,
}

pub fn parse_ambiguity(stdout: &str) -> Option<Ambiguity> {
    static RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(&format!(
            r"^ambiguous: '({dot}+)' matches ([0-9]+) definitions?",
            dot = js::DOT
        ))
        .ok()
    });
    let mut lines = stdout.split('\n');
    let head = RE.as_ref()?.captures(lines.next().unwrap_or_default())?;
    Some(Ambiguity {
        name: head.get(1)?.as_str().to_string(),
        count: js::number(head.get(2)?.as_str()),
        candidates: lines
            .map(js::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
    })
}

fn fallback_tag(mb: u64, limit: u64) -> String {
    format!(
        "[graphify CLI fallback: graph.json is {mb} MB, over the {limit} MB in-process limit, so this came from `graphify callers`, not the in-process call index. Labels are member names without their class.]"
    )
}

pub struct AffectedRequest<'a> {
    pub root: &'a str,
    pub graph_path: &'a str,
    pub mb: u64,
    pub symbol: &'a str,
    pub depth: i64,
    pub limit: usize,
    /// Only the calls that tests make.
    pub tests: bool,
    /// The checkout whose text is searched, and its files.
    pub text_root: &'a str,
    pub text_files: &'a [String],
}

/// The candidates graphify can point to: an import of the name from elsewhere
/// is listed as `(unknown)`.
fn located(amb: &Ambiguity) -> Vec<&str> {
    amb.candidates
        .iter()
        .filter_map(|c| c.split_whitespace().next())
        .filter_map(|place| place.rsplit_once(':'))
        .filter(|(_, line)| line.bytes().all(|b| b.is_ascii_digit()))
        .map(|(file, _)| file)
        .collect()
}

impl Graph {
    /// `graph_affected` through `graphify callers`: the text, and whether it is
    /// an error.
    pub async fn affected_via_cli(&self, a: AffectedRequest<'_>) -> (String, bool) {
        let name = js::trim(a.symbol.strip_suffix("()").unwrap_or(a.symbol));
        let args = [
            "callers",
            name,
            "--depth",
            &a.depth.to_string(),
            "--graph",
            a.graph_path,
        ]
        .map(String::from);
        let mut run = self.run_terse(&args, a.root).await;
        let tag = fallback_tag(a.mb, self.inproc_max_mb());
        // One real definition and an import of its name: asked again by file.
        if run.code == Some(3)
            && let Some(place) = run.only_definition()
        {
            let mut again = args.clone();
            again[1] = place;
            run = self.run_terse(&again, a.root).await;
        }

        if run.code == Some(3)
            && let Some(amb) = parse_ambiguity(said(&run))
        {
            let shown: Vec<String> = amb
                .candidates
                .iter()
                .take(12)
                .map(|c| format!("  - {c}"))
                .collect();
            let more = if amb.candidates.len() > shown.len() {
                format!("\n  … {} more", amb.candidates.len() - shown.len())
            } else {
                String::new()
            };
            let text = format!(
                "{tag}\n'{}' matches {} definitions, so no callers were listed. Retry with `Class.method` or `path/to/File.ext:name`:\n{}{more}",
                amb.name,
                js::number_to_string(amb.count),
                shown.join("\n")
            );
            return (text, false);
        }
        if run.code == Some(4) {
            let text = format!(
                "{tag}\nNo symbol matching '{name}' in the graph. {}",
                js::trim(said(&run))
            );
            return (js::trim(&text).to_string(), false);
        }
        if run.code != Some(0) {
            return (failure_text("graphify callers", &run), true);
        }

        let (mut rows, cross_check) = parse_callers(&run.stdout);
        if a.tests {
            rows.retain(|r| is_test_path(&r.file));
        }
        let (beside, more) = self.beside(&a, name, &rows).await;
        if rows.is_empty() {
            let check = cross_check.map_or(String::new(), |c| format!(" ({c})"));
            let first = if more {
                format!("The graph has no callers of '{name}'{check}.")
            } else {
                format!("No callers of '{name}' found in the graph{check}.")
            };
            return (format!("{tag}\n{first}\n{beside}"), false);
        }

        let mut merged: Vec<(&Row, Vec<&str>, usize)> = Vec::new();
        let mut at: HashMap<(&str, &str), usize> = HashMap::new();
        for r in &rows {
            match at.get(&(r.label.as_str(), r.file.as_str())) {
                Some(i) => {
                    let (_, lines, hop) = &mut merged[*i];
                    if !lines.contains(&r.line.as_str()) {
                        lines.push(&r.line);
                    }
                    *hop = (*hop).min(r.hop);
                }
                None => {
                    at.insert((&r.label, &r.file), merged.len());
                    merged.push((r, vec![&r.line], r.hop));
                }
            }
        }
        let shown = &merged[..merged.len().min(a.limit)];
        let mut out = vec![format!(
            "Callers of '{name}' — {} function(s) across {} direct call site(s):",
            merged.len(),
            rows.iter().filter(|r| r.hop == 1).count()
        )];
        for (r, lines, hop) in shown {
            let hop = if *hop > 1 {
                format!("  [depth {hop}]")
            } else {
                String::new()
            };
            out.push(format!(
                "  - {} — {}:{}{hop}",
                r.label,
                r.file,
                lines_in_order(lines)
            ));
        }
        if merged.len() > shown.len() {
            out.push(format!(
                "  … {} more (raise `limit`)",
                merged.len() - shown.len()
            ));
        }
        if let Some(check) = cross_check {
            out.push(String::new());
            out.push(format!("Cross-check: {check}"));
        }
        out.push(beside);
        out.push(String::new());
        out.push(tag);
        (out.join("\n"), false)
    }
}

impl Graph {
    /// The call lines of the text search that `rows` do not hold, and whether
    /// there are any.
    async fn beside(&self, a: &AffectedRequest<'_>, name: &str, rows: &[Row]) -> (String, bool) {
        let name = callers::asked(name).name;
        if !text::searchable(&name) || a.text_files.is_empty() {
            return (
                "The text was not searched: calls the graph has no link for are not shown.".into(),
                false,
            );
        }
        let (root, files, asked) = (a.text_root.to_string(), a.text_files.to_vec(), name.clone());
        let scan = steps::aside(move || text::search(&root, &files, &[&asked], None))
            .await
            .unwrap_or_default();
        let known = rows
            .iter()
            .filter_map(|r| Some((r.file.as_str(), crate::doc::line_of(&r.line)?)));
        let mut files: Vec<(&str, Vec<String>)> = Vec::new();
        let found = scan.names.get(&name).map(|n| n.unknown_calls(known));
        for hit in found.unwrap_or_default() {
            if a.tests && !hit.test {
                continue;
            }
            let line = format!("L{}", hit.line);
            match files.last_mut() {
                Some((file, lines)) if **file == *hit.file => lines.push(line),
                _ => files.push((&hit.file, vec![line])),
            }
        }
        if files.is_empty() {
            return (
                format!(
                    "The text search of {} source file(s) found no other call line. That does not prove there is none: a call by reflection, from a generated name or from outside this project is not seen.",
                    scan.files
                ),
                false,
            );
        }
        let total: usize = files.iter().map(|(_, lines)| lines.len()).sum();
        let mut out = vec![format!(
            "Also mentioned here — {total} call line(s) from the text search of {} source file(s), not confirmed by the graph:",
            scan.files
        )];
        for (file, lines) in files.iter().take(MENTIONS_SHOWN) {
            out.push(format!("  - {file}:{}", lines.join(",")));
        }
        if files.len() > MENTIONS_SHOWN {
            out.push(format!("  … {} more file(s)", files.len() - MENTIONS_SHOWN));
        }
        (out.join("\n"), true)
    }
}

fn to_rel(root: &str, file: &str) -> String {
    let rel = if file.starts_with('/') {
        relative(root, file)
    } else {
        file.to_string()
    };
    rel.strip_prefix("./").unwrap_or(&rel).to_string()
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let start = |c: char| c.is_ascii_alphabetic() || c == '_' || c == '$';
    chars.next().is_some_and(start) && chars.all(|c| start(c) || c.is_ascii_digit())
}

struct Symbol {
    file: String,
    /// What `graphify callers` is asked for.
    query: String,
    name: String,
}

fn bare(label: &str) -> &str {
    let label = label.strip_prefix('.').unwrap_or(label);
    label.strip_suffix("()").unwrap_or(label)
}

/// Members and free symbols of one file; a constructor as `Class.Class`.
fn symbols_of_outline(file: &str, rows: &[Row]) -> Vec<Symbol> {
    let mut constructed = HashSet::new();
    let mut current = "";
    for r in rows {
        if !r.label.starts_with('.') {
            current = &r.label;
        } else if bare(&r.label) == current {
            constructed.insert(current);
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut current = "";
    for r in rows {
        let member = r.label.starts_with('.');
        let name = bare(&r.label);
        if !is_identifier(name) {
            continue;
        }
        if !member {
            current = name;
            if constructed.contains(name) {
                continue;
            }
        }
        let query = if member && name == current {
            format!("{current}.{current}")
        } else {
            format!("{file}:{name}")
        };
        if seen.insert(query.clone()) {
            out.push(Symbol {
                file: file.to_string(),
                query,
                name: name.to_string(),
            });
        }
    }
    out
}

fn slug_of(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    out
}

/// `file.replace(/\.[^./]+$/, "")`.
fn without_extension(file: &str) -> &str {
    match file.rfind('.') {
        Some(i) if i + 1 < file.len() && !file[i + 1..].contains('/') => &file[..i],
        _ => file,
    }
}

/// The labels of the god nodes among `symbols`; `None` when the list is not one.
fn god_nodes_in(stdout: &str, symbols: &[Symbol]) -> Option<Vec<String>> {
    let list = json::parse(stdout)?;
    let mut out = Vec::new();
    for g in list.as_array().map_or(&[][..], Vec::as_slice) {
        if g.is_null() {
            return None;
        }
        let (Some(id), Some(label)) = (
            g.get("id").and_then(Value::as_str),
            g.get("label").and_then(Value::as_str),
        ) else {
            continue;
        };
        let name = label.strip_suffix("()").unwrap_or(label);
        let ours = symbols
            .iter()
            .any(|s| s.name == name && id.starts_with(&slug_of(without_extension(&s.file))));
        if ours {
            out.push(label.to_string());
        }
    }
    Some(out)
}

impl Graph {
    /// `graph_change_impact` from `graphify outline` / `callers` / `god-nodes`.
    pub async fn change_impact_via_cli(
        &self,
        root: &str,
        graph_path: &str,
        mb: u64,
        files: &[String],
    ) -> Impact {
        let started = Instant::now();
        let mut notes = Vec::new();
        let relative_files: Vec<String> = files.iter().map(|f| to_rel(root, f)).collect();
        let sorted = sorted_files(root, &relative_files);
        let changed: HashSet<&str> = sorted.iter().map(String::as_str).collect();
        let outlined = &sorted[..sorted.len().min(IMPACT_MAX_FILES)];
        if sorted.len() > outlined.len() {
            notes.push(format!(
                "{} of {} changed files were not outlined (cap {IMPACT_MAX_FILES})",
                sorted.len() - outlined.len(),
                sorted.len()
            ));
        }

        let mut unindexed: Vec<String> = sorted[outlined.len()..].to_vec();
        let mut symbols = Vec::new();
        let outlines = self.run_all(
            outlined
                .iter()
                .map(|file| {
                    ["outline", file, "--graph", graph_path]
                        .map(String::from)
                        .to_vec()
                })
                .collect(),
            root,
            None,
        );
        for (file, run) in outlined.iter().zip(outlines.await) {
            let run = run.unwrap_or_default();
            let (rows, _) = parse_callers(&run.stdout);
            if run.code != Some(0) || rows.is_empty() {
                unindexed.push(file.clone());
                continue;
            }
            symbols.extend(symbols_of_outline(file, &rows));
        }
        symbols.sort_by(|a, b| collate::compare(&a.query, &b.query));

        let traced = &symbols[..symbols.len().min(IMPACT_MAX_SYMBOLS)];
        if symbols.len() > traced.len() {
            notes.push(format!(
                "{} of {} symbols were not traced (cap {IMPACT_MAX_SYMBOLS})",
                symbols.len() - traced.len(),
                symbols.len()
            ));
        }

        let mut external: Vec<ExternalCaller> = Vec::new();
        let mut at: HashMap<(String, String, String), usize> = HashMap::new();
        let mut ambiguous = Vec::new();
        let (mut internal, mut skipped, mut failed) = (0, 0, 0);
        let runs = self
            .run_all(
                traced
                    .iter()
                    .map(|s| {
                        ["callers", &s.query, "--graph", graph_path]
                            .map(String::from)
                            .to_vec()
                    })
                    .collect(),
                root,
                Some(started + IMPACT_DEADLINE),
            )
            .await;
        for (symbol, run) in traced.iter().zip(runs) {
            let Some(run) = run else {
                skipped += 1;
                continue;
            };
            if run.code == Some(3) {
                ambiguous.push(symbol.name.clone());
                continue;
            }
            if run.code != Some(0) {
                if run.code != Some(4) {
                    failed += 1;
                }
                continue;
            }
            let mut per_symbol = 0;
            for row in parse_callers(&run.stdout).0 {
                let caller = to_rel(root, &row.file);
                if changed.contains(caller.as_str()) {
                    internal += 1;
                    continue;
                }
                if per_symbol >= CALLERS_PER_SYMBOL {
                    break;
                }
                per_symbol += 1;
                let key = (symbol.name.clone(), row.label.clone(), caller.clone());
                match at.get(&key) {
                    Some(i) => {
                        let lines = &mut external[*i].lines;
                        if !lines.contains(&row.line) {
                            lines.push(row.line);
                        }
                    }
                    None => {
                        at.insert(key, external.len());
                        external.push(ExternalCaller {
                            callee: symbol.name.clone(),
                            label: row.label,
                            file: caller,
                            lines: vec![row.line],
                        });
                    }
                }
            }
        }
        if skipped > 0 {
            notes.push(format!(
                "{skipped} symbols skipped: the {} s budget ran out",
                IMPACT_DEADLINE.as_secs()
            ));
        }
        if failed > 0 {
            notes.push(format!("{failed} lookups failed (timeout or CLI error)"));
        }

        // By name and file stem: `get` alone is shared by hundreds of nodes.
        let mut god_nodes = Vec::new();
        let args = ["god-nodes", "--top", "50", "--graph", graph_path, "--json"].map(String::from);
        let god = self.run_terse(&args, root).await;
        if god.code == Some(0) {
            match god_nodes_in(&god.stdout, &symbols) {
                Some(found) => god_nodes = found,
                None => notes.push("god nodes: output was not JSON".into()),
            }
        } else {
            notes.push("god nodes were not checked (graphify god-nodes failed)".into());
        }

        unindexed.sort_by(|a, b| js::cmp_utf16(a, b));
        ambiguous.sort_by(|a, b| js::cmp_utf16(a, b));
        ambiguous.dedup();
        external.sort_by(|a, b| {
            collate::compare(&a.callee, &b.callee).then_with(|| collate::compare(&a.file, &b.file))
        });
        Impact {
            changed_symbols: symbols.len(),
            unindexed,
            ambiguous,
            external,
            internal_sites: internal,
            communities: Vec::new(),
            god_nodes,
            mentioned: Vec::new(),
            shared_names: Vec::new(),
            searched: 0,
            unread: 0,
            tests: Default::default(),
            cycles: Vec::new(),
            fallback: Some((
                format!(
                    "graph.json is {mb} MB, over the {} MB in-process limit; answered from graphify outline / callers / god-nodes",
                    self.inproc_max_mb()
                ),
                notes,
            )),
            changed_files: sorted,
            out_of: None,
        }
    }

    /// The runs in order, a few at a time; `None` for one whose turn came after
    /// `deadline`.
    async fn run_all(
        &self,
        calls: Vec<Vec<String>>,
        cwd: &str,
        deadline: Option<Instant>,
    ) -> Vec<Option<TerseRun>> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: std::sync::Mutex<Vec<Option<TerseRun>>> =
            std::sync::Mutex::new(vec![None; calls.len()]);
        let worker = || async {
            loop {
                let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(args) = calls.get(at) else { return };
                if deadline.is_some_and(|d| Instant::now() > d) {
                    continue;
                }
                let run = self.run_terse(args, cwd).await;
                if let Some(slot) = results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(at)
                {
                    *slot = Some(run);
                }
            }
        };
        tokio::join!(worker(), worker(), worker());
        results.into_inner().unwrap_or_else(|e| e.into_inner())
    }
}
