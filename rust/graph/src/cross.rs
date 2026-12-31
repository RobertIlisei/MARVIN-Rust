//! The consumers the call graph cannot see (`cross-layer-refs.ts`): names,
//! constants and route segments the diff touched, found again by `git grep`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use aho_corasick::AhoCorasick;
use marvin_base::{fsx, js};
use marvin_files::collate;
use regex::Regex;

use crate::exec;
use crate::impact::git_raw;
use crate::path::{basename, extname, join};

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
    pub too_common: Vec<String>,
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
}

impl Plan {
    fn put(&mut self, token: &str, kind: RefKind) {
        if self.tokens.len() < MAX_TOKENS && !self.tokens.iter().any(|(t, _)| t == token) {
            self.tokens.push((token.to_string(), kind));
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

#[derive(Debug, Clone)]
pub struct Hit {
    pub file: String,
    pub line: String,
    pub text: String,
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

/// `file:line:text`, as `git grep -n` writes it.
fn hit_of(line: &str) -> Option<Hit> {
    let (file, rest) = line.split_once(':')?;
    let (at, text) = rest.split_once(':')?;
    let number = !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit());
    (number && !file.is_empty()).then(|| Hit {
        file: file.to_string(),
        line: at.to_string(),
        text: text.to_string(),
    })
}

/// Grep hits → the report; the branch's own files are not in it.
pub fn build_report(plan: &Plan, hits: &[Hit], changed: &HashSet<&str>) -> Report {
    let terms = search_terms(plan);
    // All terms in one pass over a line: a wide change has some hundred, and
    // some hundred thousand lines name one.
    let Ok(all) = AhoCorasick::new(&terms) else {
        return Report::default();
    };
    let mut named: Vec<usize> = Vec::new();
    let mut by_token: HashMap<&str, Vec<&Hit>> = HashMap::new();
    let mut files_with: HashMap<&str, Ordered> = HashMap::new();
    for h in hits {
        if changed.contains(h.file.as_str()) || IGNORED.iter().any(|p| h.file.starts_with(p)) {
            continue;
        }
        // Prose names things without depending on them.
        if one_of(&ext(&h.file), DOC) {
            continue;
        }
        named.clear();
        named.extend(
            all.find_overlapping_iter(&h.text)
                .map(|m| m.pattern().as_usize()),
        );
        named.sort_unstable();
        named.dedup();
        for t in named.iter().filter_map(|i| terms.get(*i)) {
            by_token.entry(t).or_default().push(h);
            files_with.entry(t).or_default().add(&h.file);
        }
    }

    let mut report = Report::default();
    for (token, kind) in &plan.tokens {
        let Some(found) = by_token.get(token.as_str()) else {
            continue;
        };
        if found.len() > TOO_COMMON_LINES {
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
        let mut ordered = found.clone();
        ordered.sort_by_key(|h| rank(&h.file));
        report.refs.push(Ref {
            token: token.clone(),
            kind: *kind,
            total: found.len(),
            locations: ordered
                .iter()
                .take(MAX_LOCATIONS)
                .map(|h| format!("{}:{}", h.file, h.line))
                .collect(),
        });
    }

    for (token, siblings) in &plan.siblings {
        let has = files_with.get(token.as_str());
        let mut order: Vec<&str> = Vec::new();
        let mut count: HashMap<&str, Vec<&str>> = HashMap::new();
        for s in siblings {
            for f in files_with.get(s.as_str()).map_or(&[][..], |o| &o.list) {
                let present = count.entry(f).or_default();
                if present.is_empty() {
                    order.push(f);
                }
                present.push(s);
            }
        }
        for file in order {
            let present = count.get(file).map_or(&[][..], Vec::as_slice);
            if test(&PARITY_EXEMPT, file) {
                continue;
            }
            if present.len() >= 2 && !has.is_some_and(|h| h.has(file)) {
                report.gaps.push(Gap {
                    token: token.clone(),
                    file: file.to_string(),
                    siblings: present.iter().take(4).map(|s| s.to_string()).collect(),
                });
            }
        }
    }
    report.gaps.sort_by(|a, b| {
        collate::compare(&a.token, &b.token).then_with(|| collate::compare(&a.file, &b.file))
    });
    report.gaps.truncate(40);
    report
}

/// `git grep` for any of `names`. As one expression it takes a tenth of the time
/// of a list, which git tries name by name on every line; a git without that
/// kind of expression gets the list.
async fn git_grep(
    env: &[(String, String)],
    work_dir: &str,
    options: &[&str],
    names: &[&str],
    of: Option<&str>,
    max_buffer: usize,
) -> Result<String, exec::Failure> {
    let start = ["-c", "core.quotePath=false", "grep", "-I", "--no-color"];
    // The longest first: of two that start at one place, `-F` takes it too.
    let mut longest = names.to_vec();
    longest.sort_by_key(|n| std::cmp::Reverse(n.len()));
    let any: Vec<String> = longest.iter().map(|n| regex::escape(n)).collect();
    let any = any.join("|");
    let mut args = [&start[..], options, &["-P", "-e", &any]].concat();
    args.extend(of);
    // Bytes, not characters: a file need not be UTF-8.
    let mut plain = env.to_vec();
    plain.push(("LC_ALL".into(), "C".into()));
    match git_raw(&plain, work_dir, &args, max_buffer).await {
        Err(f) if f.code == Some(128) => {}
        done => return done,
    }
    let mut args = [&start[..], options, &["-F"]].concat();
    for name in names {
        args.extend(["-e", name]);
    }
    args.extend(of);
    git_raw(env, work_dir, &args, max_buffer).await
}

/// Diff against `base`, plan the tokens, one `git grep`, the report.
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
    let mut hunks = parse_diff(&diff);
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
    let mut plan = plan_tokens(&hunks, changed_files, &read_changed);
    // Parity is about values new to the repository.
    if !plan.siblings.is_empty() {
        let new: Vec<&str> = plan.siblings.iter().map(|(t, _)| t.as_str()).collect();
        let existed = git_grep(env, work_dir, &["-h", "-o"], &new, Some(base), BIG)
            .await
            .unwrap_or_default();
        let seen: HashSet<&str> = existed
            .split('\n')
            .map(js::trim)
            .filter(|l| !l.is_empty())
            .collect();
        plan.siblings.retain(|(t, _)| !seen.contains(t.as_str()));
    }
    let search = search_terms(&plan);
    if search.is_empty() {
        return Report::default();
    }
    let names: Vec<&str> = search.iter().map(String::as_str).collect();
    // `git grep` exits 1 when nothing matches.
    let out = match git_grep(env, work_dir, &["-n"], &names, None, BIG).await {
        Ok(out) => out,
        Err(f) if f.code == Some(1) => String::new(),
        Err(f) => f.out.stdout,
    };
    let hits: Vec<Hit> = out.split('\n').filter_map(hit_of).collect();
    let changed: HashSet<&str> = changed_files.iter().map(String::as_str).collect();
    build_report(&plan, &hits, &changed)
}

/// The section appended to `graph_change_impact`'s output.
pub fn render(r: &Report) -> String {
    let mut lines = vec![
        String::new(),
        "Cross-layer references (TEXT matches, not calls — files OUTSIDE the branch that name something it changed:".to_string(),
        "a file name, a constant or key, a path segment). A contract change must update these or say why not:".to_string(),
    ];
    if r.refs.is_empty() {
        lines.push("  (none found)".into());
    } else {
        for f in &r.refs {
            let more = if f.total > f.locations.len() {
                format!(" … +{}", f.total - f.locations.len())
            } else {
                String::new()
            };
            lines.push(format!(
                "  - `{}` ({}) — {}{more}",
                f.token,
                f.kind.name(),
                f.locations.join(", ")
            ));
        }
    }
    if !r.gaps.is_empty() {
        lines.push(String::new());
        lines.push("Possible missing values (a file outside the branch lists the new value's siblings but NOT the new value —".into());
        lines.push("an enum, spec or label table that was not updated):".into());
        for g in &r.gaps {
            lines.push(format!(
                "  - `{}` missing from {} (it lists {})",
                g.token,
                g.file,
                g.siblings.join(", ")
            ));
        }
    }
    if !r.too_common.is_empty() {
        lines.push(String::new());
        let shown: Vec<&str> = r.too_common.iter().take(12).map(String::as_str).collect();
        lines.push(format!(
            "Not traced (too widespread to mean one thing): {}",
            shown.join(", ")
        ));
    }
    lines.join("\n")
}
