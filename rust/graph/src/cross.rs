//! The consumers the call graph cannot see (`cross-layer-refs.ts`): names,
//! constants and route segments the diff touched, found again in the text of
//! the tracked files.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js};
use marvin_files::collate;
use regex::Regex;

use crate::impact::git_raw;
use crate::path::{basename, extname, join};
use crate::rows::{Size, ask_again};
use crate::steps;
use crate::tracked::{self, Asked, Places, Seen};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    File,
    Identifier,
    Path,
}

impl RefKind {
    pub fn name(self) -> &'static str {
        match self {
            RefKind::File => "file",
            RefKind::Identifier => "identifier",
            RefKind::Path => "path",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub token: String,
    pub kind: RefKind,
    pub locations: Vec<String>,
    pub total: usize,
}

/// A value this branch added that a file listing its siblings does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub token: String,
    pub file: String,
    pub siblings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub refs: Vec<Ref>,
    pub gaps: Vec<Gap>,
    /// There are more of them than these; how many was not counted.
    pub more_gaps: bool,
    pub too_common: Vec<String>,
    /// Names of the change that were not looked for: there were too many.
    pub over: usize,
    /// Files that were not read in time.
    pub left_out: usize,
}

/// A list without repeats that keeps the order of arrival.
#[derive(Debug, Clone, Default)]
pub struct Ordered {
    pub list: Vec<String>,
    seen: HashSet<String>,
}

impl Ordered {
    pub fn add(&mut self, s: &str) {
        if !self.seen.contains(s) {
            self.seen.insert(s.to_string());
            self.list.push(s.to_string());
        }
    }
    pub fn has(&self, s: &str) -> bool {
        self.seen.contains(s)
    }
}

fn one_of(name: &str, set: &[&str]) -> bool {
    set.contains(&name)
}

/// Files whose name is the contract other layers use.
const NAMED_BY_OTHERS: &[&str] = &[
    ".toml",
    ".yml",
    ".yaml",
    ".json",
    ".properties",
    ".conf",
    ".ini",
    ".env",
    ".sh",
    ".bash",
    ".sql",
    ".xml",
    ".tf",
    ".hcl",
    ".cfg",
    ".service",
];
/// Where a lowercase key is a config key rather than prose or a variable.
const CONFIG: &[&str] = &[
    ".toml",
    ".yml",
    ".yaml",
    ".properties",
    ".conf",
    ".ini",
    ".env",
    ".cfg",
    ".tf",
    ".hcl",
    ".service",
];
const DOC: &[&str] = &[".md", ".mdx", ".txt", ".rst", ".adoc"];
const SHELL: &[&str] = &[".sh", ".bash", ".zsh"];
const GENERIC: &[&str] = &[
    "package.json",
    "tsconfig.json",
    "settings.json",
    "config.json",
    "config.yml",
    "config.yaml",
    "docker-compose.yml",
    "compose.yml",
    "values.yaml",
    "application.yml",
    "application.yaml",
    "pom.xml",
    "build.gradle",
    "index.json",
    "schema.json",
    "openapi.yaml",
    "openapi.json",
];
const IGNORED: &[&str] = &[
    "graphify-out/",
    ".marvin/",
    "node_modules/",
    "vendor/",
    "dist/",
    "build/",
    ".next/",
];

const SMALL_FILE_SEGMENTS: usize = 3;
const MAX_TOKENS: usize = 80;
const MAX_LOCATIONS: usize = 8;
const TOO_COMMON_LINES: usize = 150;
const MAX_GAPS: usize = 40;
const SIBLINGS_SHOWN: usize = 4;
/// Characters of a short answer.
const REFS_SHARE: usize = 1500;
const GAPS_SHARE: usize = 600;

macro_rules! regex {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($pattern).ok());
    };
}

regex!(
    UPPER_SNAKE,
    r"(?-u:\b)[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+(?-u:\b)"
);
regex!(
    PATH_LITERAL,
    r#"["'`](/[A-Za-z0-9_{}$:.\-]+(?:/[A-Za-z0-9_{}$:.\-]+)+)["'`]"#
);
regex!(
    CONFIG_KEY_LINE,
    &format!(
        r"^{ws}*(?:export{ws}+)?([A-Za-z][A-Za-z0-9_.-]*){ws}*[:=]",
        ws = js::WS
    )
);
regex!(
    PARITY_EXEMPT,
    r"(?i-u)(^|/)(migrations?|db/migrate|alembic|versions|tests?|__tests__|fixtures?|testdata)/|\.(test|spec)\.[a-z]+$|(^|/)docs?/"
);
regex!(
    TEST_PATH,
    r"(^|/)(tests?|__tests__|e2e|spec)/|\.(test|spec)\.[a-z]+$|(Test|IT)\.java$"
);
regex!(DOT_ENTRY, r"(^|/)\.");
regex!(DIFF_NAME, &format!(r" b/({dot}+)$", dot = js::DOT));

fn test(re: &LazyLock<Option<Regex>>, text: &str) -> bool {
    re.as_ref().is_some_and(|r| r.is_match(text))
}

fn ext(file: &str) -> String {
    extname(file).to_lowercase()
}

#[derive(Debug, Clone, Default)]
pub struct Hunk {
    pub file: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub context: Vec<String>,
}

/// `git diff -U3` output as per-hunk line groups.
pub fn parse_diff(diff: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut file = String::new();
    let mut open = false;
    for line in diff.split('\n') {
        if line.starts_with("diff --git ") {
            open = false;
            file = DIFF_NAME
                .as_ref()
                .and_then(|r| r.captures(line))
                .and_then(|c| c.get(1))
                .map_or(String::new(), |m| m.as_str().to_string());
            continue;
        }
        if ["+++ ", "--- ", "index "]
            .iter()
            .any(|p| line.starts_with(p))
        {
            continue;
        }
        if line.starts_with("@@") {
            hunks.push(Hunk {
                file: file.clone(),
                ..Hunk::default()
            });
            open = true;
            continue;
        }
        let Some(hunk) = hunks.last_mut().filter(|_| open) else {
            continue;
        };
        if let Some(rest) = line.strip_prefix('+') {
            hunk.added.push(rest.to_string());
        } else if let Some(rest) = line.strip_prefix('-') {
            hunk.removed.push(rest.to_string());
        } else if let Some(rest) = line.strip_prefix(' ') {
            hunk.context.push(rest.to_string());
        }
    }
    hunks
}

fn config_keys(lines: &[String], out: &mut Ordered) {
    for l in lines {
        let key = CONFIG_KEY_LINE
            .as_ref()
            .and_then(|r| r.captures(l))
            .and_then(|c| c.get(1))
            .map(|m| m.as_str());
        if let Some(k) = key
            && k.len() >= 8
            && k.contains(['_', '-'])
        {
            out.add(k);
        }
    }
}

fn constants<'a>(lines: impl IntoIterator<Item = &'a String>) -> Ordered {
    let mut out = Ordered::default();
    let Some(re) = UPPER_SNAKE.as_ref() else {
        return out;
    };
    for l in lines {
        for m in re.find_iter(l) {
            if m.len() >= 8 {
                out.add(m.as_str());
            }
        }
    }
    out
}

/// Static route segments worth searching for: no parameters, distinctive.
pub fn route_segments(text: &str) -> Ordered {
    let mut out = Ordered::default();
    let Some(re) = PATH_LITERAL.as_ref() else {
        return out;
    };
    for m in re.captures_iter(text) {
        for seg in m.get(1).map_or("", |m| m.as_str()).split('/') {
            if seg.is_empty() || seg.contains(['{', '}', '$', ':']) {
                continue;
            }
            if seg.len() >= 8 && seg.contains(['-', '_']) {
                out.add(seg);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// Token and kind, in priority order.
    pub tokens: Vec<(String, RefKind)>,
    /// Added constants and the sibling constants around them.
    pub siblings: Vec<(String, Vec<String>)>,
    /// Further tokens, over the number that is looked for.
    pub over: HashSet<String>,
}

impl Plan {
    fn put(&mut self, token: &str, kind: RefKind) {
        if self.tokens.iter().any(|(t, _)| t == token) {
            return;
        }
        if self.tokens.len() < MAX_TOKENS {
            self.tokens.push((token.to_string(), kind));
        } else {
            self.over.insert(token.to_string());
        }
    }
}

/// `^[\s"'`\-\[(,]*TOKEN\b`: in list-item position, not a name declared beside
/// the values.
fn leads(line: &str, token: &str) -> bool {
    let rest = line.trim_start_matches(|c| js::is_ws(c) || "\"'`-[(,".contains(c));
    rest.strip_prefix(token).is_some_and(|after| {
        !after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The diff and the changed files' text → what to search for.
pub fn plan_tokens(
    hunks: &[Hunk],
    changed_files: &[String],
    read_changed: &dyn Fn(&str) -> Option<String>,
) -> Plan {
    let mut removed_ids = Ordered::default();
    let mut added_ids = Ordered::default();
    let mut plan = Plan::default();

    for h in hunks {
        let ext = ext(&h.file);
        if one_of(&ext, DOC) {
            continue;
        }
        let is_config = one_of(&ext, CONFIG) || basename(&h.file).starts_with(".env");
        let mut removed = constants(&h.removed);
        let mut added = constants(&h.added);
        if is_config {
            config_keys(&h.removed, &mut removed);
            config_keys(&h.added, &mut added);
        }
        for t in &removed.list {
            if !added.has(t) {
                removed_ids.add(t);
            }
        }
        for t in &added.list {
            if !removed.has(t) {
                added_ids.add(t);
            }
        }
        // Parity: a new constant among neighbours. Shell and config files set
        // variables, which are not alternatives of one type.
        if is_config || one_of(&ext, SHELL) {
            continue;
        }
        let around = constants(h.context.iter().chain(&h.added));
        for t in constants(&h.added).list {
            if removed.has(&t) || !h.added.iter().any(|l| leads(l, &t)) {
                continue;
            }
            let mut siblings: Vec<String> = around
                .list
                .iter()
                .filter(|s| **s != t && !added_ids.has(s))
                .cloned()
                .collect();
            if siblings.len() >= 2 {
                siblings.truncate(12);
                match plan.siblings.iter_mut().find(|(held, _)| *held == t) {
                    Some(held) => held.1 = siblings,
                    None => plan.siblings.push((t, siblings)),
                }
            }
        }
    }

    // A removed name matters only when the branch no longer has it at all.
    let branch_text = changed_files
        .iter()
        .filter(|f| !one_of(&ext(f), DOC))
        .map(|f| read_changed(f).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    for t in &removed_ids.list {
        if !branch_text.contains(t.as_str()) {
            plan.put(t, RefKind::Identifier);
        }
    }
    for f in changed_files {
        let base = basename(f);
        if base.encode_utf16().count() < 8 || one_of(base, GENERIC) {
            continue;
        }
        if one_of(&ext(base), NAMED_BY_OTHERS) || base == "Dockerfile" || base.starts_with(".env") {
            plan.put(base, RefKind::File);
        }
    }
    // Path segments of the changed lines, and all of a small file's.
    let mut by_file: HashMap<&str, Ordered> = HashMap::new();
    for h in hunks {
        if one_of(&ext(&h.file), DOC) {
            continue;
        }
        let set = by_file.entry(h.file.as_str()).or_default();
        let text: Vec<&str> = h
            .added
            .iter()
            .chain(&h.removed)
            .chain(&h.context)
            .map(String::as_str)
            .collect();
        for seg in route_segments(&text.join("\n")).list {
            set.add(&seg);
        }
    }
    for f in changed_files {
        if one_of(&ext(f), DOC) {
            continue;
        }
        let mut segments = by_file.get(f.as_str()).cloned().unwrap_or_default();
        if let Some(text) = read_changed(f) {
            let all = route_segments(&text);
            if all.list.len() <= SMALL_FILE_SEGMENTS {
                for seg in all.list {
                    segments.add(&seg);
                }
            }
        }
        for seg in &segments.list {
            plan.put(seg, RefKind::Path);
        }
    }
    plan
}

fn search_terms(plan: &Plan) -> Vec<String> {
    let mut all = Ordered::default();
    for (t, _) in &plan.tokens {
        all.add(t);
    }
    for (t, _) in &plan.siblings {
        all.add(t);
    }
    for (_, siblings) in &plan.siblings {
        for s in siblings {
            all.add(s);
        }
    }
    all.list
}

/// Whether the places of a name in `file` are told: prose names things without
/// depending on them.
fn told(file: &str) -> bool {
    !IGNORED.iter().any(|p| file.starts_with(p)) && !one_of(&ext(file), DOC)
}

/// The places found → the report; the branch's own files are not in it.
fn build_report(plan: &Plan, names: &[String], files: &[String], seen: &Seen) -> Report {
    let none = Places::default();
    let at: HashMap<&str, usize> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let places = |name: &str| at.get(name).map_or(&none, |i| &seen.places[*i]);
    let mut report = Report {
        left_out: seen.left_out,
        over: plan.over.len(),
        ..Report::default()
    };
    for (token, kind) in &plan.tokens {
        let found = places(token);
        if found.lines == 0 {
            continue;
        }
        if found.lines > TOO_COMMON_LINES {
            report.too_common.push(token.clone());
            continue;
        }
        // A dotfile or a test names a file far more often than it needs it.
        let rank = |f: &str| {
            if test(&DOT_ENTRY, f) {
                2
            } else {
                u8::from(test(&TEST_PATH, f))
            }
        };
        let mut ordered = found.at.clone();
        ordered.sort_by_key(|(file, _)| rank(&files[*file]));
        report.refs.push(Ref {
            token: token.clone(),
            kind: *kind,
            total: found.lines,
            locations: ordered
                .iter()
                .take(MAX_LOCATIONS)
                .map(|(file, line)| format!("{}:{line}", files[*file]))
                .collect(),
        });
    }

    // The first of the list are shown, so the names go in its order and the
    // rest is not made: a wide change has some million.
    let mut ordered: Vec<&(String, Vec<String>)> = plan.siblings.iter().collect();
    ordered.sort_by(|a, b| collate::compare(&a.0, &b.0));
    for (i, (token, siblings)) in ordered.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|p| ordered.get(p));
        if report.gaps.len() >= MAX_GAPS
            && before.is_some_and(|(before, _)| collate::compare(before, token).is_ne())
        {
            report.more_gaps = true;
            break;
        }
        let has: HashSet<usize> = places(token).files.iter().copied().collect();
        // A list of words that every file has comes to some hundred million
        // places: only what is shown is kept.
        let mut present: HashMap<usize, Vec<&String>> = HashMap::new();
        for s in siblings {
            for file in &places(s).files {
                let shown = present.entry(*file).or_default();
                if shown.len() < SIBLINGS_SHOWN {
                    shown.push(s);
                }
            }
        }
        for (file, siblings) in present {
            let name = &files[file];
            if siblings.len() < 2 || has.contains(&file) || test(&PARITY_EXEMPT, name) {
                continue;
            }
            report.gaps.push(Gap {
                token: token.clone(),
                file: name.clone(),
                siblings: siblings.into_iter().cloned().collect(),
            });
        }
    }
    report.gaps.sort_by(|a, b| {
        collate::compare(&a.token, &b.token)
            .then_with(|| collate::compare(&a.file, &b.file))
            .then_with(|| a.file.cmp(&b.file))
    });
    report.more_gaps |= report.gaps.len() > MAX_GAPS;
    report.gaps.truncate(MAX_GAPS);
    report
}

/// The files git tracks under `work_dir`, without those it takes for binary by
/// an attribute.
async fn listed(env: &[(String, String)], work_dir: &str, args: &[&str]) -> Option<Vec<String>> {
    let args = [args, &["--", ".", ":(exclude,attr:-diff)"]].concat();
    let out = git_raw(env, work_dir, &args, 64 * 1024 * 1024).await.ok()?;
    let listed = out.split('\0').filter(|f| !f.is_empty());
    let mut files: Vec<String> = listed.map(str::to_string).collect();
    // A file in a merge conflict is listed once per side.
    files.dedup();
    Some(files)
}

/// Diff against `base`, plan the names, one pass over the text, the report.
pub async fn cross_layer_references(
    env: &[(String, String)],
    work_dir: &str,
    base: &str,
    changed_files: &[String],
) -> Report {
    const BIG: usize = 32 * 1024 * 1024;
    let mut diff_args = vec![
        "-c",
        "core.quotePath=false",
        "--literal-pathspecs",
        "diff",
        "-U3",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        base,
        "--",
    ];
    diff_args.extend(changed_files.iter().map(String::as_str));
    let diff = git_raw(env, work_dir, &diff_args, BIG)
        .await
        .unwrap_or_default();
    let (dir, changed) = (work_dir.to_string(), changed_files.to_vec());
    let Ok(mut plan) = steps::aside(move || {
        let _step = steps::time("plan-names");
        plan_of(&dir, &diff, &changed)
    })
    .await
    else {
        return Report::default();
    };
    let names = search_terms(&plan);
    steps::count("names", names.len());
    if names.is_empty() {
        return Report::default();
    }
    // Parity is about values new to the repository.
    let parity = !plan.siblings.is_empty();
    let (files, changed) = tokio::join!(listed(env, work_dir, &["ls-files", "-z"]), async {
        if !parity {
            return None;
        }
        let args = [
            "diff",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--relative",
            "-z",
            base,
        ];
        listed(env, work_dir, &args).await
    });
    let Some(files) = files else {
        return Report::default();
    };
    let (env, dir, base) = (env.to_vec(), work_dir.to_string(), base.to_string());
    let own: HashSet<String> = changed_files.iter().cloned().collect();
    let done = steps::aside(move || {
        let _step = steps::time("search-names");
        let changed = changed.map(HashSet::from_iter);
        let added: HashSet<&str> = plan.siblings.iter().map(|(t, _)| t.as_str()).collect();
        let perhaps_new: Vec<usize> = (0..names.len())
            .filter(|i| added.contains(names[*i].as_str()))
            .collect();
        let asked = Asked {
            env: &env,
            root: &dir,
            files: &files,
            names: &names,
            perhaps_new: &perhaps_new,
            base: &base,
            changed: changed.as_ref(),
            at_most: TOO_COMMON_LINES,
        };
        let seen = tracked::search(&asked, |file| told(file) && !own.contains(file));
        let had: HashSet<&str> = seen.existed.iter().map(|i| names[*i].as_str()).collect();
        plan.siblings.retain(|(t, _)| !had.contains(t.as_str()));
        build_report(&plan, &names, &files, &seen)
    });
    done.await.unwrap_or_default()
}

/// What the diff and the text of the changed files give to search for.
fn plan_of(work_dir: &str, diff: &str, changed_files: &[String]) -> Plan {
    let read_changed = |rel: &str| -> Option<String> {
        // `rel` can be the model's: nothing outside the repository, by path or link.
        let path = Path::new(&join(work_dir, rel)).canonicalize().ok()?;
        if !path.starts_with(Path::new(work_dir).canonicalize().ok()?) {
            return None;
        }
        fsx::read_text(&path)
            .ok()
            .map(|t| js::slice_to(&t, 400_000))
    };
    let mut hunks = parse_diff(diff);
    let in_diff: HashSet<String> = hunks.iter().map(|h| h.file.clone()).collect();
    // An untracked file has no diff: all of it is added.
    for f in changed_files {
        if in_diff.contains(f) {
            continue;
        }
        if let Some(text) = read_changed(f).filter(|t| !t.is_empty()) {
            hunks.push(Hunk {
                file: f.clone(),
                added: text.split('\n').map(str::to_string).collect(),
                ..Hunk::default()
            });
        }
    }
    plan_tokens(&hunks, changed_files, &read_changed)
}

/// The section appended to `graph_change_impact`'s output.
pub fn render(r: &Report, size: Size) -> String {
    let mut lines = vec![
        String::new(),
        "Cross-layer references (TEXT matches, not calls — files OUTSIDE the branch that name something it changed:".to_string(),
        "a file name, a constant or key, a path segment). A contract change must update these or say why not:".to_string(),
    ];
    let mut refs: Vec<&Ref> = r.refs.iter().collect();
    let places = match size {
        Size::Rows(_) => MAX_LOCATIONS,
        Size::Short => {
            // What stands in few places is more likely the one that is meant.
            refs.sort_by_key(|f| f.total);
            3
        }
    };
    let rows = refs.iter().map(|f| {
        let shown = &f.locations[..f.locations.len().min(places)];
        let more = match f.total - shown.len() {
            0 => String::new(),
            left => format!(" … +{left}"),
        };
        format!(
            "  - `{}` ({}) — {}{more}",
            f.token,
            f.kind.name(),
            shown.join(", ")
        )
    });
    let whole = match size {
        Size::Rows(n) => Size::Rows(n.max(MAX_TOKENS)),
        Size::Short => size,
    };
    if r.refs.is_empty() {
        lines.push("  (none found)".into());
    }
    whole.add(&mut lines, rows.collect(), REFS_SHARE, ask_again);
    if r.over > 0 {
        lines.push(format!(
            "  {} more name(s) of the change were not looked for (at most {MAX_TOKENS} are): pass `files` for one part of it.",
            r.over
        ));
    }
    if !r.gaps.is_empty() {
        lines.push(String::new());
        lines.push("Possible missing values (a file outside the branch lists the new value's siblings but NOT the new value —".into());
        lines.push("an enum, spec or label table that was not updated):".into());
        let rows = r.gaps.iter().map(|g| {
            format!(
                "  - `{}` missing from {} (it lists {})",
                g.token,
                g.file,
                g.siblings.join(", ")
            )
        });
        whole.add(&mut lines, rows.collect(), GAPS_SHARE, ask_again);
        if r.more_gaps {
            lines.push(format!(
                "  There are more than {MAX_GAPS}; the others were not counted: pass `files` for one part of the change."
            ));
        }
    }
    if !r.too_common.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "Not traced (too widespread to mean one thing): {}",
            size.names(&r.too_common, 12)
        ));
    }
    if r.left_out > 0 {
        lines.push(String::new());
        lines.push(format!(
            "NOT COMPLETE: the time ran out before {} file(s) were read, so places can be missing here and a value can be listed as missing that is not new. Pass `files` for a smaller question.",
            r.left_out
        ));
    }
    lines.join("\n")
}
