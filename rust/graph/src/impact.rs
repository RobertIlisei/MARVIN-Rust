//! The blast radius of a diff: git names the files, the graph their symbols,
//! the call index who reaches in from outside, and a text search the calls the
//! graph has no link for.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use marvin_base::js;
use marvin_files::collate;

use crate::callers::{is_definition, simple_name};
use crate::calls::{CallIndex, Site, callers_of, is_constructor};
use crate::cross;
use crate::cycles;
use crate::doc::{Link, Node, line_of};
use crate::exec::{self, Run};
use crate::path::{basename, relative};
use crate::reach::{self, Graphed, Tests, Why};
use crate::read::Resolver;
use crate::rows::{self, Size};
use crate::steps;
use crate::text::{self, lang_of};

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
    /// How many the branch changes, when not all of them were analysed.
    pub out_of: Option<usize>,
    pub unindexed: Vec<String>,
    pub changed_symbols: usize,
    pub ambiguous: Vec<String>,
    pub external: Vec<ExternalCaller>,
    pub internal_sites: usize,
    pub communities: Vec<Touched>,
    pub god_nodes: Vec<String>,
    /// Calls from outside that only the text search found.
    pub mentioned: Vec<ExternalCaller>,
    /// Changed names with more than one definition: their text was not read.
    pub shared_names: Vec<String>,
    /// Files whose text was searched; nothing when no search ran.
    pub searched: usize,
    /// Files it left out: too large, unreadable, or not reached in time.
    pub unread: usize,
    /// The tests the change can break.
    pub tests: Tests,
    /// Import circles with a changed file.
    pub cycles: Vec<Vec<String>>,
    /// Why and what was cut, when the graphify CLI answered.
    pub fallback: Option<(String, Vec<String>)>,
}

const CALLERS_PER_SYMBOL: usize = 40;
const CYCLES_SHOWN: usize = 3;
const MENTIONS_SHOWN: usize = 25;
/// Rows of each list while the answer is not long.
const CALLERS_SHOWN: usize = 40;
const NAMES_SHOWN: usize = 15;
/// With more tests than this the rows do not fit in an answer that is not
/// shortened, beside everything else it has to say.
const TESTS_LISTED: usize = 60;
/// Widely used files that are named apart: each brings a tenth of the tests,
/// and no fewer than this.
const WIDE: usize = 3;
const WIDELY: usize = 10;
/// Characters for the changed files and their number of tests.
const FILES_SHARE: usize = 600;

fn to_rel(work_dir: &str, file: &str) -> String {
    if file.starts_with('/') {
        relative(work_dir, file)
    } else {
        file.to_string()
    }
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
    pub links: &'a [Link],
    pub resolver: &'a Resolver,
    pub index: &'a CallIndex,
    pub files: &'a [String],
    pub god_ids: &'a HashSet<String>,
    /// The checkout whose text is searched, and its files.
    pub text_root: &'a str,
    pub text_files: &'a [String],
    /// Definitions per name in the whole graph, when `nodes` is a part of it.
    pub defined: Option<&'a HashMap<String, usize>>,
}

/// The calls of `sites`, one entry per function and file.
fn by_function(sites: &[Site]) -> Vec<(&Site, Vec<&str>)> {
    let mut out: Vec<(&Site, Vec<&str>)> = Vec::new();
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    for site in sites {
        let i = *at.entry((&site.caller, &site.file)).or_insert_with(|| {
            out.push((site, Vec::new()));
            out.len() - 1
        });
        let lines = &mut out[i].1;
        if !site.location.is_empty() && !lines.contains(&&*site.location) {
            lines.push(&site.location);
        }
    }
    out
}

/// Calls of the changed names outside the changed files that no link of the
/// graph stands for. A name defined twice is left out: the text does not say
/// which one is meant.
fn mentions(args: &Change<'_>, changed: &[&Node], own: &HashSet<&str>, out: &mut Impact) {
    let mut defined: HashMap<&str, usize> = HashMap::new();
    if args.defined.is_none() {
        for n in args.nodes.iter().filter(|n| is_definition(n)) {
            *defined.entry(simple_name(n)).or_default() += 1;
        }
    }
    let mut names: HashMap<&str, &Node> = HashMap::new();
    for n in changed {
        let name = simple_name(n);
        let lang = n.file().and_then(lang_of);
        if !text::searchable(name) || lang.is_none_or(|l| l.constructor == name) {
            continue;
        }
        let count = match args.defined {
            Some(whole) => whole.get(name).copied().unwrap_or(1),
            None => defined.get(name).copied().unwrap_or(1),
        };
        if count > 1 {
            out.shared_names.push(name.to_string());
        } else {
            names.insert(name, n);
        }
    }
    out.shared_names.sort_by(|a, b| js::cmp_utf16(a, b));
    out.shared_names.dedup();
    let files: Vec<String> = args
        .text_files
        .iter()
        .filter(|f| !own.contains(f.as_str()))
        .cloned()
        .collect();
    let asked: Vec<&str> = names.keys().copied().collect();
    if files.is_empty() || own.iter().all(|f| lang_of(f).is_none()) {
        return;
    }
    let step = steps::time("search-text");
    // A deleted file is listed no more, and its tests still name it.
    let mut listed = files.clone();
    listed.extend(own.iter().map(|f| f.to_string()));
    let change = reach::Change {
        root: args.text_root,
        text_files: &listed,
        files: own,
        names: None,
        types: &[],
    };
    let graphed = Graphed {
        root: args.work_dir,
        nodes: args.nodes,
        links: args.links,
        index: args.index,
    };
    // The lines the graph has, by name and file.
    let known: HashMap<&str, HashMap<String, Vec<u32>>> = names
        .iter()
        .map(|(name, node)| {
            let mut lines: HashMap<String, Vec<u32>> = HashMap::new();
            for site in args.index.by_id.get(node.id_text()).into_iter().flatten() {
                if let Some(line) = line_of(&site.location) {
                    let file = to_rel(args.work_dir, &site.file);
                    lines.entry(file).or_default().push(line);
                }
            }
            (*name, lines)
        })
        .collect();
    let keep = |name: &str, file: &str, named: &mut text::Named| {
        let family = |f: &str| lang_of(f).map(|l| l.family);
        let defined = names.get(name).and_then(|n| n.file()).and_then(family);
        if family(file) != defined {
            named.hits.clear();
            return;
        }
        let lines = known.get(name).and_then(|files| files.get(file));
        named.keep_unknown_calls(lines.into_iter().flatten().copied());
    };
    let scan;
    (scan, out.tests) = reach::search(&change, &files, &asked, None, &graphed, keep);
    drop(step);
    steps::count("searched", scan.files);
    steps::count("symbols", changed.len());
    out.searched = scan.files;
    out.unread = scan.skipped;
    for (name, found) in &scan.names {
        let mut place_of: HashMap<&str, usize> = HashMap::new();
        for hit in &found.hits {
            let line = format!("L{}", hit.line);
            match place_of.get(&*hit.file) {
                Some(i) => out.mentioned[*i].lines.push(line),
                None => {
                    place_of.insert(&hit.file, out.mentioned.len());
                    out.mentioned.push(ExternalCaller {
                        callee: name.clone(),
                        label: String::new(),
                        file: hit.file.to_string(),
                        lines: vec![line],
                    });
                }
            }
        }
    }
    out.mentioned.sort_by(|a, b| {
        collate::compare(&a.callee, &b.callee).then_with(|| collate::compare(&a.file, &b.file))
    });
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
    let changed_names: HashSet<&str> = changed.iter().map(|n| simple_name(n)).collect();
    for n in &changed {
        let symbol = simple_name(n);
        // The extraction cache knows names, not ids: one name is asked once.
        let by_name = args.index.by_id.is_empty();
        if symbol.is_empty() || (by_name && !seen.insert(symbol)) {
            continue;
        }
        // Its calls are listed under the class.
        if args.index.class_of.get(n.id_text()).is_some_and(|class| {
            changed_names.contains(&**class)
                && is_constructor(symbol, class, n.file().unwrap_or_default())
        }) {
            continue;
        }
        let found = if by_name {
            let result = callers_of(args.index, symbol, 1, Some(&label_of));
            if result.ambiguous {
                ambiguous.push(symbol.to_string());
                continue;
            }
            by_function(
                args.index
                    .by_callee
                    .get(symbol)
                    .map_or(&[][..], Vec::as_slice),
            )
        } else {
            by_function(
                args.index
                    .by_id
                    .get(n.id_text())
                    .map_or(&[][..], Vec::as_slice),
            )
        };
        let mut per_symbol = 0;
        for (c, sites) in found {
            let caller_rel = to_rel(args.work_dir, &c.file);
            if changed_set.contains(caller_rel.as_str()) {
                internal += sites.len().max(1);
                continue;
            }
            if per_symbol >= CALLERS_PER_SYMBOL {
                break;
            }
            per_symbol += 1;
            let label = caller_label(args.resolver.label(&c.caller), &c.caller);
            let key = (symbol.to_string(), label.clone(), caller_rel.clone());
            match at.get(&key) {
                Some(i) => {
                    let lines = &mut external[*i].lines;
                    for l in sites {
                        if !lines.iter().any(|held| held == l) {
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
                        lines: sites.iter().map(|l| l.to_string()).collect(),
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
    let mut out = Impact {
        changed_symbols: changed.len(),
        unindexed,
        ambiguous,
        external,
        internal_sites: internal,
        communities,
        god_nodes,
        ..Impact::default()
    };
    mentions(&args, &changed, &changed_set, &mut out);
    // A part of a large graph has no import links.
    out.cycles = cycles::through(args.nodes, args.links, args.work_dir, &changed_set);
    out.changed_files = changed_files;
    out
}

/// Tool output and dependencies, never the branch's own work.
const NOISE: [&str; 4] = [
    ":(exclude).marvin",
    ":(exclude)graphify-out",
    ":(exclude)node_modules",
    ":(exclude,glob)**/node_modules/**",
];
pub const MAX_FILES: usize = 5000;
/// Checks of a whole branch that run at a time.
pub(crate) const AT_ONCE: usize = 2;
/// One more waits this long for its turn, then runs beside them.
pub const WAIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone)]
pub struct Branch {
    pub base: String,
    pub merge_base: String,
    /// At most as many as were asked for, of `total`.
    pub files: Vec<String>,
    pub total: usize,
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

#[derive(Clone, Copy)]
struct Git<'a> {
    env: &'a [(String, String)],
    work_dir: &'a str,
}

impl Git<'_> {
    async fn raw(self, args: &[&str]) -> Result<String, String> {
        git_raw(self.env, self.work_dir, args, 64 * 1024 * 1024)
            .await
            .map_err(|f| f.message)
    }

    async fn line(self, args: &[&str]) -> Result<String, String> {
        self.raw(args).await.map(|out| js::trim(&out).to_string())
    }

    /// The files a command lists, without tool and dependency folders. `-z`:
    /// without it git quotes a name that is not ASCII, which then matches
    /// nothing in the graph (the original's fault).
    async fn files(self, args: &[&str]) -> Result<Vec<String>, String> {
        let mut args = args.to_vec();
        args.extend(["-z", "--", "."]);
        args.extend(NOISE);
        let out = self.raw(&args).await?;
        let names = out.split('\0').filter(|f| !f.is_empty());
        Ok(names.map(str::to_string).collect())
    }

    /// The files that differ between two commits, or a commit and the disk.
    async fn between(self, ends: &[&str]) -> Result<HashSet<String>, String> {
        let mut args = vec!["diff", "--name-only", "--no-renames"];
        args.extend(ends);
        self.files(&args).await.map(HashSet::from_iter)
    }

    /// Where `base` and the merge of all `tips` part.
    async fn merge_base(self, base: &str, tips: &[String]) -> Result<String, String> {
        let mut args = vec!["merge-base", base];
        args.extend(tips.iter().map(String::as_str));
        self.line(&args).await
    }
}

/// Of every branch this one may come from, the nearest: a tab cut from a working
/// line is not diffed against an old `main`, and a line that was pushed after
/// its local branch was last moved, or the other way round, counts with what is
/// newest of the two. Only what is on the disk is asked. `tips` is HEAD, and
/// what an open merge brings.
async fn nearest_base(git: Git<'_>, tips: &[String]) -> String {
    let mut candidates = Vec::new();
    if let Ok(head) = git
        .line(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .await
    {
        candidates.push(head);
    }
    let mut lines: Vec<String> = vec!["main".into(), "master".into()];
    if let Ok(list) = git.line(&["worktree", "list", "--porcelain"]).await {
        let first = list.split("\n\n").next().unwrap_or_default();
        let branch = first
            .split(['\n', '\r'])
            .find_map(|l| l.strip_prefix("branch refs/heads/"))
            .filter(|b| !b.is_empty());
        lines.extend(branch.map(str::to_string));
    }
    for line in ["main", "master"] {
        candidates.extend([format!("origin/{line}"), line.to_string()]);
    }
    let own = git
        .line(&["symbolic-ref", "--quiet", "--short", "HEAD"])
        .await
        .unwrap_or_default();
    let remotes = git.line(&["remote"]).await.unwrap_or_default();
    for line in &lines {
        candidates.push(line.clone());
        if *line == own {
            continue;
        }
        let set = git
            .line(&[
                "for-each-ref",
                "--format=%(upstream:remotename) %(upstream)",
                &format!("refs/heads/{line}"),
            ])
            .await
            .unwrap_or_default();
        let (remote, upstream) = set.split_once(' ').unwrap_or_default();
        match upstream.strip_prefix("refs/remotes/") {
            Some(upstream) => {
                candidates.extend([upstream.to_string(), format!("{remote}/{line}")]);
            }
            None => candidates.extend(remotes.lines().map(|r| format!("{r}/{line}"))),
        }
    }
    let head = git.line(&["rev-parse", "HEAD"]).await.unwrap_or_default();
    let own_copy = format!("/{own}");
    let mut best: Option<(String, f64)> = None;
    let mut at_head = String::new();
    let mut seen = HashSet::new();
    for candidate in candidates {
        if !seen.insert(candidate.clone()) {
            continue;
        }
        let Ok(sha) = git
            .line(&["rev-parse", "--verify", "--quiet", &candidate])
            .await
        else {
            continue;
        };
        if sha == head && (candidate == own || candidate.ends_with(&own_copy)) {
            if at_head.is_empty() {
                at_head = candidate;
            }
            continue;
        }
        let Ok(merge_base) = git.merge_base(&candidate, tips).await else {
            continue;
        };
        let mut args = vec!["rev-list", "--count"];
        args.extend(tips.iter().map(String::as_str));
        let not = format!("^{merge_base}");
        args.push(&not);
        let Ok(count) = git.line(&args).await else {
            continue;
        };
        let distance = js::number(&count);
        if distance.is_finite() && best.as_ref().is_none_or(|(_, d)| distance < *d) {
            best = Some((candidate, distance));
        }
    }
    best.map_or(at_head, |b| b.0)
}

/// What the branch changes against `base`, the working tree and untracked files
/// included, from the merge base on. What a merge that is still open brought in
/// unchanged is not the branch's.
pub async fn changed_files_on_branch(
    env: &[(String, String)],
    work_dir: &str,
    base: Option<&str>,
    max_files: usize,
) -> Result<Branch, String> {
    let git = Git { env, work_dir };
    let mut tips = vec!["HEAD".to_string()];
    if let Ok(place) = git.line(&["rev-parse", "--git-path", "MERGE_HEAD"]).await
        && let Ok(heads) = std::fs::read_to_string(Path::new(work_dir).join(place))
    {
        let commits = heads.lines().map(str::trim);
        tips.extend(commits.filter(|h| is_commit_id(h)).map(str::to_string));
    }
    let mut resolved = base.map(js::trim).unwrap_or_default().to_string();
    if resolved.is_empty() {
        resolved = nearest_base(git, &tips).await;
    }
    if resolved.is_empty() {
        return Err("could not resolve a base branch — pass `base` (e.g. \"origin/main\")".into());
    }
    let merge_base = git.merge_base(&resolved, &tips).await?;
    let mut all = git.files(&["diff", "--name-only", &merge_base]).await?;
    let mut notes = Vec::new();
    if tips.len() > 1 {
        let (mut brought, mut by_hand) = (HashSet::new(), Vec::new());
        for theirs in &tips[1..] {
            let fork = git.line(&["merge-base", "HEAD", theirs]).await?;
            let here = git.between(&["HEAD", theirs]).await?;
            let ours = git.between(&[&fork, "HEAD"]).await?;
            let differs = git.between(&[theirs]).await?;
            for file in git.between(&[&fork, theirs]).await? {
                // Changed on both sides and taken from the other one: that was
                // somebody's choice, not the merge's.
                let chosen = ours.contains(&file) && here.contains(&file);
                if differs.contains(&file) || chosen {
                    by_hand.push(file);
                } else {
                    brought.insert(file);
                }
            }
        }
        by_hand.retain(|f| !brought.contains(f));
        // Still in conflict, whatever stands in the file now.
        let open = git
            .files(&["diff", "--name-only", "--diff-filter=U"])
            .await?;
        brought.retain(|f| !open.contains(f));
        all.retain(|f| !brought.contains(f));
        all.extend(by_hand);
        all.extend(open);
        notes.push(format!(
            "A merge is open: {} file(s) it brought in unchanged are not listed.",
            brought.len()
        ));
    }
    all.extend(
        git.files(&["ls-files", "--others", "--exclude-standard"])
            .await?,
    );
    all.sort_by(|a, b| js::cmp_utf16(a, b));
    all.dedup();
    let total = all.len();
    if total > max_files {
        notes.push(format!(
            "Partial: this branch changes {total} files; only the first {max_files} of {total} (alphabetical) were analysed. Pass `files` to analyse a specific subset."
        ));
    }
    all.truncate(max_files);
    Ok(Branch {
        base: resolved,
        merge_base,
        files: all,
        total,
        note: (!notes.is_empty()).then(|| notes.join("\n")),
    })
}

fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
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

/// One block: the tests, what reaches the change from outside, and then what it
/// touches. Without `limit` a long answer shows the first rows of each list.
pub fn render(
    r: &Impact,
    layers: &cross::Report,
    base: Option<&str>,
    limit: Option<usize>,
) -> String {
    if let Some(rows) = limit {
        return written(r, layers, base, Size::Rows(rows));
    }
    let whole = written(r, layers, base, Size::Rows(CALLERS_SHOWN));
    if whole.len() <= rows::LONGEST {
        return whole;
    }
    written(r, layers, base, Size::Short)
}

fn written(r: &Impact, layers: &cross::Report, base: Option<&str>, size: Size) -> String {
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
    let of = r.out_of.map(|n| format!(" of {n}")).unwrap_or_default();
    lines.push(format!(
        "{head}: {}{of} file(s), {} code symbol(s), {} external caller(s), {} internal call site(s).",
        r.changed_files.len(),
        r.changed_symbols,
        r.external.len(),
        r.internal_sites
    ));
    if size == Size::Short {
        lines.push(
            "Shortened: each list starts with its most important entries and gives its full number."
                .into(),
        );
    }
    lines.push(String::new());
    if !r.tests.found.is_empty() {
        tests(r, size, &mut lines);
    } else if r.searched > 0 {
        lines.push("Tests to run: none found that imports, calls or names what changed.".into());
    } else {
        lines.push("Tests to run: not looked for, the text was not searched.".into());
    }
    callers(r, size, &mut lines);
    lines.push(cross::render(layers, size));
    touched(r, size, &mut lines);
    lines.join("\n")
}

/// The tests to run. Of very many, the ones to start with, which files bring
/// them, and where the rest is had.
fn tests(r: &Impact, size: Size, lines: &mut Vec<String>) {
    let of = |wanted: fn(&Why) -> bool| r.tests.found.iter().filter(move |t| wanted(&t.why));
    let further = of(|w| matches!(w, Why::Through(_))).count();
    let unsure = of(|w| matches!(w, Why::Named(_))).count();
    let sure = r.tests.found.len() - further - unsure;
    if sure + further <= TESTS_LISTED {
        lines.push(format!("Tests to run: {} file(s).", r.tests.found.len()));
        lines.extend(r.tests.render(size, "it", rows::ask_again));
        return;
    }
    let unsure = match unsure {
        0 => String::new(),
        n => format!(", {n} not confirmed"),
    };
    lines.push(format!(
        "Tests to run: {sure} file(s) that use what changed, {further} one step further{unsure}."
    ));
    if r.changed_files.len() == 1 {
        lines.extend(r.tests.render(size, "it", rows::ask_again));
        return;
    }
    brought(&r.tests, size, lines);
    let mut shown = r.tests.clone();
    if further > 0 {
        lines.push(format!(
            "  not listed are the {further} one step further, which use code that uses it: ask with one of the files, `files: [\"path/to/File.ext\"]`"
        ));
        shown.found.retain(|t| !matches!(t.why, Why::Through(_)));
    }
    let it = "it, those of little used files first";
    lines.extend(shown.render(size, it, rows::ask_again));
}

/// How many tests each changed file brings, the few that bring most apart.
fn brought(tests: &Tests, size: Size, lines: &mut Vec<String>) {
    let brought = tests.brought();
    let mut order: Vec<usize> = (0..brought.len()).filter(|i| brought[*i] > 0).collect();
    order.sort_by_key(|i| std::cmp::Reverse(brought[*i]));
    let all = tests.found.iter().filter(|t| !t.of.is_empty()).count();
    let wide = order.iter().take(WIDE);
    let mut wide = wide
        .filter(|i| brought[**i] >= WIDELY.max(all / 10))
        .count();
    let by_wide = |t: &&reach::Test| t.of.iter().any(|i| order[..wide].contains(i));
    if tests.found.iter().filter(by_wide).count() * 2 <= all {
        wide = 0;
    }
    let named = |of: &[usize]| -> Vec<String> {
        let name = |i: &usize| format!("{} ({})", tests.files[*i], brought[*i]);
        of.iter().map(name).collect()
    };
    if wide > 0 {
        let wide = named(&order[..wide]).join(", ");
        lines.push(format!("  most come through: {wide}"));
    }
    // The tests of a file with a single one stand first in the list below.
    let single = order
        .iter()
        .skip(wide)
        .filter(|i| brought[**i] == 1)
        .count();
    let rest = named(&order[wide..order.len() - single]);
    let silent = tests.files.iter().zip(&brought);
    let silent = silent
        .filter(|(f, n)| **n == 0 && lang_of(f).is_some() && !text::is_test_path(f))
        .count();
    let mut room = FILES_SHARE;
    let fits = rest.iter().take_while(|name| {
        let fits = name.len() + 2 <= room;
        room = room.saturating_sub(name.len() + 2);
        fits
    });
    let fits = match size {
        Size::Rows(n) => n.min(rest.len()),
        Size::Short => fits.count(),
    };
    let other = if wide > 0 { "other " } else { "" };
    let mut parts = Vec::new();
    if !rest.is_empty() {
        let mut names = rest[..fits].join(", ");
        if rest.len() > fits {
            let (left, all) = (rest.len() - fits, rest.len().min(rows::MOST));
            names.push_str(&format!(" and {left} more (ask with `limit`: {all})"));
        }
        parts.push(format!("through the {other}changed files: {names}"));
    }
    if single > 0 {
        parts.push(format!(
            "one test each through {single} {other}changed file(s)"
        ));
    }
    if silent > 0 {
        parts.push(format!("no test uses {silent} of the changed files"));
    }
    if !parts.is_empty() {
        lines.push(format!("  {}", parts.join("; ")));
    }
}

/// The calls from outside: those of the graph, and those only the text has.
fn callers(r: &Impact, size: Size, lines: &mut Vec<String>) {
    let in_order = |all: &[ExternalCaller]| -> Vec<ExternalCaller> {
        let mut all = all.to_vec();
        if size == Size::Short {
            // Tests have their own list, and the name with the most callers
            // can break the most.
            let mut callers: HashMap<String, usize> = HashMap::new();
            for c in &all {
                *callers.entry(c.callee.clone()).or_default() += 1;
            }
            all.sort_by_key(|c| {
                let many = callers.get(&c.callee).copied().unwrap_or_default();
                (
                    text::is_test_path(&c.file),
                    std::cmp::Reverse(many),
                    c.callee.clone(),
                )
            });
        }
        all
    };
    lines.push(String::new());
    lines.push(
        "External callers (code OUTSIDE the branch that reaches into it — review these first):"
            .into(),
    );
    if r.external.is_empty() {
        lines.push("  (the graph has none)".into());
    }
    let mut current = String::new();
    let mut rows = Vec::new();
    for c in in_order(&r.external) {
        let mut row = String::new();
        if c.callee != current {
            row = format!("  {}:\n", c.callee);
            current = c.callee;
        }
        let ordered = lines_in_order(&c.lines);
        let colon = if c.lines.is_empty() { "" } else { ":" };
        row.push_str(&format!("    - {} — {}{colon}{ordered}", c.label, c.file));
        rows.push(row);
    }
    size.add(lines, rows, 2000, rows::ask_again);
    lines.push(String::new());
    if r.searched == 0 {
        lines.push("The text was not searched: calls the graph has no link for are not shown. graph_affected searches it for one symbol.".into());
    } else if r.mentioned.is_empty() {
        lines.push(format!(
            "The text search of {} other file(s) found no further call of a changed symbol. Calls by reflection or from a generated name are not seen.",
            r.searched
        ));
    } else {
        let total: usize = r.mentioned.iter().map(|m| m.lines.len()).sum();
        lines.push(format!(
            "Also mentioned here — {total} call line(s) from the text search of {} other file(s), not confirmed by the graph:",
            r.searched
        ));
        let found = in_order(&r.mentioned);
        let rows = found.iter().map(|m| {
            let places = lines_in_order(&m.lines);
            format!("  - {} — {}:{places}", m.callee, m.file)
        });
        let size = match size {
            Size::Rows(n) => Size::Rows(n.max(MENTIONS_SHOWN)),
            Size::Short => size,
        };
        size.add(lines, rows.collect(), 700, |left, _| {
            let hidden = &found[found.len() - left..];
            let left_lines: usize = hidden.iter().map(|m| m.lines.len()).sum();
            format!("  … {left_lines} more line(s) in {left} place(s): ask graph_affected for one symbol")
        });
    }
    if r.unread > 0 {
        lines.push(format!(
            "NOT COMPLETE: the text of {} more file(s) was not read (over 2 MB, unreadable, or the time ran out).",
            r.unread
        ));
    }
    if !r.shared_names.is_empty() {
        lines.push(format!(
            "The text was not checked for {} changed name(s) that have more than one definition: {}.",
            r.shared_names.len(),
            size.names(&r.shared_names, NAMES_SHOWN)
        ));
    }
}

/// What the change is part of, and what could not be told.
fn touched(r: &Impact, size: Size, lines: &mut Vec<String>) {
    if !r.cycles.is_empty() {
        lines.push(String::new());
        lines.push("Import circles with a changed file:".into());
        for circle in r.cycles.iter().take(CYCLES_SHOWN) {
            lines.push(format!("  - {} -> {}", circle.join(" -> "), circle[0]));
        }
        if r.cycles.len() > CYCLES_SHOWN {
            lines.push(format!("  … {} more", r.cycles.len() - CYCLES_SHOWN));
        }
    }
    if !r.god_nodes.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "GOD NODES TOUCHED (structural spine — widest coupling in the repo): {}",
            size.names(&r.god_nodes, NAMES_SHOWN)
        ));
    }
    if !r.communities.is_empty() {
        lines.push(String::new());
        lines.push("Communities touched:".into());
        let rows = r.communities.iter().map(|c| {
            let name = c
                .name
                .clone()
                .unwrap_or_else(|| format!("community {}", js::number_to_string(c.id)));
            format!("  - {name} — {} symbol(s)", c.symbols)
        });
        size.add(lines, rows.collect(), 300, rows::ask_again);
    }
    if !r.ambiguous.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "Not traced (the call data has names only, and these are too common): {} — ask graph_affected with `path/to/File.ext:name` if one of these matters.",
            size.names(&r.ambiguous, NAMES_SHOWN)
        ));
    }
    if !r.unindexed.is_empty() {
        lines.push(String::new());
        let shown = match size {
            Size::Rows(_) => NAMES_SHOWN,
            Size::Short => 5,
        };
        lines.push(format!(
            "Changed but not in the graph ({}): {} — docs/config, or code the graph has not indexed yet (`/graphify . --update`).",
            r.unindexed.len(),
            size.names(&r.unindexed, shown)
        ));
    }
}
