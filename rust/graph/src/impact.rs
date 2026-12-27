//! The blast radius of a diff (`change-impact.ts`): git names the files, the
//! graph their symbols, the call index who reaches in from outside.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use marvin_base::js;
use marvin_files::collate;

use crate::calls::{CallIndex, callers_of, symbol_of};
use crate::doc::Node;
use crate::exec::{self, Run};
use crate::path::{basename, relative};
use crate::read::Resolver;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalCaller {
    pub callee: String,
    pub label: String,
    pub file: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Touched {
    pub id: f64,
    pub name: Option<String>,
    pub symbols: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Impact {
    pub changed_files: Vec<String>,
    pub unindexed: Vec<String>,
    pub changed_symbols: usize,
    pub ambiguous: Vec<String>,
    pub external: Vec<ExternalCaller>,
    pub internal_sites: usize,
    pub communities: Vec<Touched>,
    pub god_nodes: Vec<String>,
    /// Why and what was cut, when the graphify CLI answered.
    pub fallback: Option<(String, Vec<String>)>,
}

const CALLERS_PER_SYMBOL: usize = 40;

fn to_rel(work_dir: &str, file: &str) -> String {
    if file.starts_with('/') {
        relative(work_dir, file)
    } else {
        file.to_string()
    }
}

fn callee_name(n: &Node) -> &str {
    let s = symbol_of(n.name());
    s.rsplit('.').next().unwrap_or(s)
}

fn caller_label(label: Option<&str>, nid: &str) -> String {
    match label.filter(|l| !l.is_empty()) {
        Some(label) => label.to_string(),
        None => match nid.split('_').rfind(|p| !p.is_empty()) {
            Some(last) => format!("{last}()"),
            None => nid.to_string(),
        },
    }
}

pub(crate) fn sorted_files(work_dir: &str, files: &[String]) -> Vec<String> {
    let mut out: Vec<String> = files.iter().map(|f| to_rel(work_dir, f)).collect();
    out.sort_by(|a, b| js::cmp_utf16(a, b));
    out.dedup();
    out
}

pub struct Change<'a> {
    pub work_dir: &'a str,
    pub nodes: &'a [Node],
    pub resolver: &'a Resolver,
    pub index: &'a CallIndex,
    pub files: &'a [String],
    pub god_ids: &'a HashSet<String>,
}

/// Graph, call index and changed files → the report.
pub fn change_impact(args: Change<'_>) -> Impact {
    let changed_files = sorted_files(args.work_dir, args.files);
    let changed_set: HashSet<&str> = changed_files.iter().map(String::as_str).collect();
    let mut indexed = HashSet::new();
    let mut changed: Vec<&Node> = Vec::new();
    for n in args.nodes {
        let Some(file) = n.file() else { continue };
        if n.file_type.as_deref().unwrap_or("code") != "code" {
            continue;
        }
        let rel = to_rel(args.work_dir, file);
        if !changed_set.contains(rel.as_str()) {
            continue;
        }
        indexed.insert(rel);
        // A file is a node too; nothing calls it.
        if n.label()
            .is_none_or(|l| l.is_empty() || l != basename(file))
        {
            changed.push(n);
        }
    }
    let unindexed: Vec<String> = changed_files
        .iter()
        .filter(|f| !indexed.contains(*f))
        .cloned()
        .collect();

    let label_of = |nid: &str| args.resolver.label(nid);
    let mut external: Vec<ExternalCaller> = Vec::new();
    let mut at: HashMap<(String, String, String), usize> = HashMap::new();
    let mut ambiguous = Vec::new();
    let mut internal = 0;
    let mut seen = HashSet::new();
    for n in &changed {
        let symbol = callee_name(n);
        if symbol.is_empty() || !seen.insert(symbol) {
            continue;
        }
        let result = callers_of(args.index, symbol, 1, Some(&label_of));
        if result.ambiguous {
            ambiguous.push(symbol.to_string());
            continue;
        }
        let mut per_symbol = 0;
        for c in result.callers {
            let caller_rel = to_rel(args.work_dir, &c.file);
            if changed_set.contains(caller_rel.as_str()) {
                internal += c.lines.len().max(1);
                continue;
            }
            if per_symbol >= CALLERS_PER_SYMBOL {
                break;
            }
            per_symbol += 1;
            let label = caller_label(args.resolver.label(&c.nid), &c.nid);
            let key = (symbol.to_string(), label.clone(), caller_rel.clone());
            match at.get(&key) {
                Some(i) => {
                    let lines = &mut external[*i].lines;
                    for l in &c.lines {
                        if !lines.iter().any(|held| held.as_str() == &**l) {
                            lines.push(l.to_string());
                        }
                    }
                }
                None => {
                    at.insert(key, external.len());
                    external.push(ExternalCaller {
                        callee: symbol.to_string(),
                        label,
                        file: caller_rel,
                        lines: c.lines.iter().map(|l| l.to_string()).collect(),
                    });
                }
            }
        }
    }
    external.sort_by(|a, b| {
        collate::compare(&a.callee, &b.callee).then_with(|| collate::compare(&a.file, &b.file))
    });

    let mut communities: Vec<Touched> = Vec::new();
    for n in &changed {
        let Some(id) = n.community else { continue };
        let name = crate::read::real_community_name(n.community_name.as_deref());
        let found = communities.iter_mut().find(|c| c.id == id);
        match found {
            Some(c) => {
                c.symbols += 1;
                if c.name.is_none() {
                    c.name = name.map(str::to_string);
                }
            }
            None => communities.push(Touched {
                id,
                name: name.map(str::to_string),
                symbols: 1,
            }),
        }
    }
    communities.sort_by_key(|c| std::cmp::Reverse(c.symbols));
    ambiguous.sort_by(|a, b| js::cmp_utf16(a, b));
    let god_nodes = changed
        .iter()
        .filter(|n| n.id.as_deref().is_some_and(|id| args.god_ids.contains(id)))
        .map(|n| n.name().to_string())
        .collect();
    Impact {
        changed_symbols: changed.len(),
        changed_files,
        unindexed,
        ambiguous,
        external,
        internal_sites: internal,
        communities,
        god_nodes,
        fallback: None,
    }
}

/// Tool output and dependencies, never the branch's own work.
const NOISE: [&str; 4] = [
    ":(exclude).marvin",
    ":(exclude)graphify-out",
    ":(exclude)node_modules",
    ":(exclude,glob)**/node_modules/**",
];
pub const MAX_FILES: usize = 5000;

#[derive(Debug, Clone)]
pub struct Branch {
    pub base: String,
    pub merge_base: String,
    pub files: Vec<String>,
    pub note: Option<String>,
}

pub(crate) async fn git_raw(
    env: &[(String, String)],
    cwd: &str,
    args: &[&str],
    max_buffer: usize,
) -> Result<String, exec::Failure> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    exec::run(Run {
        cwd: Some(cwd),
        timeout: Duration::from_secs(30),
        max_buffer,
        ..Run::new("git", &args, env)
    })
    .await
    .map(|out| out.stdout)
}

/// What the branch changes against `base`, the working tree and untracked files
/// included, from the merge base on.
pub async fn changed_files_on_branch(
    env: &[(String, String)],
    work_dir: &str,
    base: Option<&str>,
    max_files: usize,
) -> Result<Branch, String> {
    let git = |args: Vec<String>| async move {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git_raw(env, work_dir, &args, 64 * 1024 * 1024)
            .await
            .map(|out| js::trim(&out).to_string())
            .map_err(|f| f.message)
    };
    let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
    let mut resolved = base.map(js::trim).unwrap_or_default().to_string();
    if resolved.is_empty() {
        // Of every branch this one may come from, the nearest: a tab cut from
        // a working line is not diffed against an old `main`.
        let mut candidates = Vec::new();
        if let Ok(head) = git(words("symbolic-ref --short refs/remotes/origin/HEAD")).await {
            candidates.push(head);
        }
        candidates.extend(words("origin/main main origin/master master"));
        if let Ok(list) = git(words("worktree list --porcelain")).await {
            let first = list.split("\n\n").next().unwrap_or_default();
            let branch = first
                .split(['\n', '\r'])
                .find_map(|l| l.strip_prefix("branch refs/heads/"))
                .filter(|b| !b.is_empty());
            candidates.extend(branch.map(str::to_string));
        }
        let head = git(words("rev-parse HEAD")).await.unwrap_or_default();
        let mut best: Option<(String, f64)> = None;
        let mut at_head = String::new();
        let mut seen = HashSet::new();
        for candidate in candidates {
            if !seen.insert(candidate.clone()) {
                continue;
            }
            let Ok(sha) = git(vec![
                "rev-parse".into(),
                "--verify".into(),
                "--quiet".into(),
                candidate.clone(),
            ])
            .await
            else {
                continue;
            };
            if sha == head {
                if at_head.is_empty() {
                    at_head = candidate;
                }
                continue;
            }
            let Ok(merge_base) =
                git(vec!["merge-base".into(), candidate.clone(), "HEAD".into()]).await
            else {
                continue;
            };
            let Ok(count) = git(vec![
                "rev-list".into(),
                "--count".into(),
                format!("{merge_base}..HEAD"),
            ])
            .await
            else {
                continue;
            };
            let distance = js::number(&count);
            if distance.is_finite() && best.as_ref().is_none_or(|(_, d)| distance < *d) {
                best = Some((candidate, distance));
            }
        }
        resolved = best.map_or(at_head, |b| b.0);
    }
    if resolved.is_empty() {
        return Err("could not resolve a base branch — pass `base` (e.g. \"origin/main\")".into());
    }
    let merge_base = git(vec!["merge-base".into(), resolved.clone(), "HEAD".into()]).await?;
    // `-z`: without it git quotes a name that is not ASCII, which then matches
    // nothing in the graph (the original's fault).
    let mut tracked = vec!["diff", "--name-only", "-z", merge_base.as_str(), "--", "."];
    tracked.extend(NOISE);
    let mut untracked = vec![
        "ls-files",
        "--others",
        "--exclude-standard",
        "-z",
        "--",
        ".",
    ];
    untracked.extend(NOISE);
    let mut all = Vec::new();
    for args in [tracked, untracked] {
        let out = git_raw(env, work_dir, &args, 64 * 1024 * 1024)
            .await
            .map_err(|f| f.message)?;
        all.extend(
            out.split('\0')
                .filter(|f| !f.is_empty())
                .map(str::to_string),
        );
    }
    all.sort_by(|a, b| js::cmp_utf16(a, b));
    all.dedup();
    let total = all.len();
    let note = (total > max_files).then(|| {
        format!(
            "Partial: this branch changes {total} files; only the first {max_files} of {total} (alphabetical) were analysed. Pass `files` to analyse a specific subset."
        )
    });
    all.truncate(max_files);
    Ok(Branch {
        base: resolved,
        merge_base,
        files: all,
        note,
    })
}

/// `L9` before `L188`: the digits as a number.
pub(crate) fn line_number(line: &str) -> f64 {
    let digits: String = line.chars().filter(char::is_ascii_digit).collect();
    js::number(&digits)
}

pub(crate) fn lines_in_order<S: AsRef<str>>(lines: &[S]) -> String {
    let mut ordered: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
    ordered.sort_by(|a, b| line_number(a).total_cmp(&line_number(b)));
    ordered.join(",")
}

/// One block, in a reviewer's reading order.
pub fn render(r: &Impact, base: Option<&str>, limit: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    if let Some((reason, notes)) = &r.fallback {
        lines.push(format!(
            "[graphify CLI fallback: {reason}. Communities are not available in this mode; caller labels are member names without their class.]"
        ));
        lines.extend(notes.iter().map(|n| format!("[cut: {n}]")));
        lines.push(String::new());
    }
    let head = match base.filter(|b| !b.is_empty()) {
        Some(base) => format!("Branch vs {base}"),
        None => "Changed files".into(),
    };
    lines.push(format!(
        "{head}: {} file(s), {} code symbol(s), {} external caller(s), {} internal call site(s).",
        r.changed_files.len(),
        r.changed_symbols,
        r.external.len(),
        r.internal_sites
    ));
    if !r.god_nodes.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "GOD NODES TOUCHED (structural spine — widest coupling in the repo): {}",
            r.god_nodes.join(", ")
        ));
    }
    if !r.communities.is_empty() {
        lines.push(String::new());
        lines.push("Communities touched:".into());
        for c in r.communities.iter().take(12) {
            let name = c
                .name
                .clone()
                .unwrap_or_else(|| format!("community {}", js::number_to_string(c.id)));
            lines.push(format!("  - {name} — {} symbol(s)", c.symbols));
        }
    }
    lines.push(String::new());
    lines.push(
        "External callers (code OUTSIDE the branch that reaches into it — review these first):"
            .into(),
    );
    if r.external.is_empty() {
        lines.push("  (none found — the branch's symbols are not called from unchanged code, or are reached dynamically)".into());
    } else {
        let mut current = "";
        for c in r.external.iter().take(limit) {
            if c.callee != current {
                current = &c.callee;
                lines.push(format!("  {}:", c.callee));
            }
            let ordered = lines_in_order(&c.lines);
            let colon = if c.lines.is_empty() { "" } else { ":" };
            lines.push(format!("    - {} — {}{colon}{ordered}", c.label, c.file));
        }
        if r.external.len() > limit {
            lines.push(format!(
                "  … {} more (raise `limit`)",
                r.external.len() - limit
            ));
        }
    }
    if !r.ambiguous.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "Not traced (name too common to mean anything): {} — use graph_affected with a scoped grep if one of these matters.",
            r.ambiguous.join(", ")
        ));
    }
    if !r.unindexed.is_empty() {
        lines.push(String::new());
        let shown: Vec<&str> = r.unindexed.iter().take(15).map(String::as_str).collect();
        lines.push(format!(
            "Changed but not in the graph ({}): {}{} — docs/config, or code the graph has not indexed yet (`/graphify . --update`).",
            r.unindexed.len(),
            shown.join(", "),
            if r.unindexed.len() > 15 { ", …" } else { "" }
        ));
    }
    lines.join("\n")
}
