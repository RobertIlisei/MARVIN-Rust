//! A project's instruction files and path rules (`instruction-files.ts`,
//! `instruction-rules.ts`). The hooks read them too.

use std::collections::HashSet;
use std::fs;
use std::sync::LazyLock;

use marvin_base::js;
use marvin_files::links::LinkGuard;
use marvin_files::nodefs::{dirname, realpath_sync, resolve};

use crate::texts;
use crate::util::{fill, join, re};

const CLAUDE_FILES: [&str; 3] = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"];
const AGENTS_FILES: [&str; 2] = ["AGENTS.md", ".claude/AGENTS.md"];
const MAX_HOPS: u32 = 4;
const DUPLICATE_CONTAINMENT: f64 = 0.5;
const MAX_RULE_FILES: usize = 200;
const MAX_RULE_BYTES: u64 = 256 * 1024;
const MAX_DEPTH: u32 = 6;
const MAX_BRACE_PATTERNS: usize = 1000;
const MAX_PATTERNS_PER_RULE: usize = 64;
const MAX_PATTERN_LENGTH: usize = 300;

pub struct Section {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Loaded,
    Imported,
    Duplicate,
}

#[derive(Default)]
pub struct Instructions {
    pub sections: Vec<Section>,
    /// Every file involved, in reading order.
    pub files: Vec<(String, Role)>,
}

#[derive(Default)]
pub struct Rules {
    pub always: Vec<Rule>,
    pub scoped: Vec<Rule>,
    /// Files that were not loaded, with the reason.
    pub skipped: Vec<(String, String)>,
}

/// What one walk over imports carries along.
struct Walk<'a> {
    guard: &'a LinkGuard,
    seen: HashSet<String>,
    imported: Vec<String>,
    /// A file that was there could not be read; the original throws.
    failed: bool,
}

impl<'a> Walk<'a> {
    fn new(guard: &'a LinkGuard) -> Self {
        Walk {
            guard,
            seen: HashSet::new(),
            imported: Vec::new(),
            failed: false,
        }
    }

    /// One file of the project with its imports expanded; what it pulled in
    /// follows it in `files`.
    fn load(&mut self, out: &mut Instructions, path: String, content: &str) {
        out.files.push((path.clone(), Role::Loaded));
        let text = expand(content, &path, self, 0);
        let imported = self.imported.drain(..);
        out.files.extend(imported.map(|p| (p, Role::Imported)));
        out.sections.push(Section { path, text });
    }
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub path: String,
    pub text: String,
    pub patterns: Vec<String>,
}

fn is_file(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

fn read(path: &str) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// One line outside a code span: every `@path` naming a file of the project is
/// replaced by that file.
fn import(part: &str, from: &str, walk: &mut Walk, hops: u32) -> String {
    static AT: LazyLock<regex::Regex> = LazyLock::new(|| {
        let nws = format!(
            "[^{}`",
            js::WS.trim_start_matches('[').trim_end_matches(']')
        );
        re(&format!(r"(^|{})@({nws}]+)", js::WS))
    });
    AT.replace_all(part, |m: &regex::Captures| {
        let (whole, lead, target) = (&m[0], &m[1], &m[2]);
        let candidate = if target.starts_with('/') {
            target.to_string()
        } else {
            resolve(dirname(from), target)
        };
        if !is_file(&candidate) {
            return whole.to_string();
        }
        let real = realpath_sync(&candidate)
            .ok()
            .filter(|_| walk.guard.allows(&candidate));
        let Some(real) = real else {
            return format!("{whole} (not loaded: outside the project)");
        };
        if !walk.seen.insert(real) {
            return lead.to_string();
        }
        walk.imported.push(candidate.clone());
        let content = read(&candidate).unwrap_or_else(|| {
            walk.failed = true;
            String::new()
        });
        let body = expand(&content, &candidate, walk, hops + 1);
        format!("{lead}{}", js::trim(&body))
    })
    .into_owned()
}

fn expand(content: &str, from: &str, walk: &mut Walk, hops: u32) -> String {
    static FENCE: LazyLock<regex::Regex> = LazyLock::new(|| re(&format!(r"^{}*(```|~~~)", js::WS)));
    static SPAN: LazyLock<regex::Regex> = LazyLock::new(|| re(r"`[^`]*`"));
    let mut fenced = false;
    let lines: Vec<String> = content
        .split('\n')
        .map(|line| {
            if FENCE.is_match(line) {
                fenced = !fenced;
                return line.to_string();
            }
            if fenced || hops >= MAX_HOPS {
                return line.to_string();
            }
            let mut out = String::new();
            let mut at = 0;
            for span in SPAN.find_iter(line) {
                let before = line.get(at..span.start()).unwrap_or_default();
                out.push_str(&import(before, from, walk, hops));
                out.push_str(span.as_str());
                at = span.end();
            }
            let rest = line.get(at..).unwrap_or_default();
            out.push_str(&import(rest, from, walk, hops));
            out
        })
        .collect();
    lines.join("\n")
}

fn normalised_lines(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split('\n')
        .map(|l| js::trim(&js::collapse_ws(l)).to_string())
        .filter(|l| !l.is_empty())
}

/// The `CLAUDE.md` and `AGENTS.md` files of one directory, imports expanded; an
/// `AGENTS.md` that mostly repeats the other is left out. `None` when a file
/// could not be read: the original throws there.
pub fn resolve_instructions(dir: &str, root: &str) -> Option<Instructions> {
    resolve_instructions_with(dir, root, &LinkGuard::new(root))
}

/// The same, naming what it did not read on `guard`.
pub(crate) fn resolve_instructions_with(
    dir: &str,
    root: &str,
    guard: &LinkGuard,
) -> Option<Instructions> {
    let (out, failed) = walk_instructions(dir, root, guard);
    (!failed).then_some(out)
}

/// The same as far as the hooks need it.
pub fn resolve_instruction_files(dir: &str, root: &str) -> Vec<Section> {
    walk_instructions(dir, root, &LinkGuard::new(root))
        .0
        .sections
}

fn walk_instructions(dir: &str, root: &str, guard: &LinkGuard) -> (Instructions, bool) {
    let mut out = Instructions::default();
    if realpath_sync(root).is_err() {
        return (out, false);
    }
    let mut walk = Walk::new(guard);
    let present = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .map(|f| join(dir, f))
            .filter(|p| is_file(p))
            .collect()
    };
    let claude = present(&CLAUDE_FILES);
    for path in &claude {
        let real = realpath_sync(path)
            .ok()
            .filter(|r| guard.allows(path) && !walk.seen.contains(r));
        let Some(real) = real else { continue };
        let Some(content) = read(path) else {
            walk.failed = true;
            continue;
        };
        walk.seen.insert(real);
        walk.load(&mut out, path.clone(), &content);
    }
    let held: HashSet<String> = out
        .sections
        .iter()
        .flat_map(|s| normalised_lines(&s.text))
        .collect();
    let mut duplicates = Vec::new();
    for path in present(&AGENTS_FILES) {
        let real = realpath_sync(&path)
            .ok()
            .filter(|r| guard.allows(&path) && !walk.seen.contains(r));
        let Some(real) = real else { continue };
        let Some(content) = read(&path) else {
            walk.failed = true;
            continue;
        };
        if !claude.is_empty() {
            let lines: Vec<String> = normalised_lines(&content).collect();
            let same = lines.iter().filter(|l| held.contains(*l)).count();
            if lines.is_empty() || same as f64 / lines.len() as f64 >= DUPLICATE_CONTAINMENT {
                duplicates.push((path, Role::Duplicate));
                continue;
            }
        }
        walk.seen.insert(real);
        walk.load(&mut out, path, &content);
    }
    out.files.extend(duplicates);
    (out, walk.failed)
}

struct Front {
    body: String,
    paths: Vec<String>,
}

fn unquote(s: &str) -> String {
    static COMMENT: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"{}+#{}*$", js::WS, js::DOT)));
    let t = COMMENT.replace(js::trim(s), "");
    let quoted = t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')));
    if quoted {
        t.get(1..t.len() - 1).unwrap_or_default().to_string()
    } else {
        t.into_owned()
    }
}

/// Split at the commas outside braces and quotes.
fn split_top(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0u32;
    let mut quote = None;
    let mut cur = String::new();
    for ch in s.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '{' => depth += 1,
            None if ch == '}' => depth = depth.saturating_sub(1),
            None if ch == ',' && depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            None => {}
        }
        cur.push(ch);
    }
    parts.push(cur);
    parts
}

/// A rule file's body and its `paths`, or why the front matter is broken.
fn parse_frontmatter(src: &str) -> Result<Front, &'static str> {
    static OPEN: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^---[ \t]*\r?\n"));
    // `/^---[ \t]*$/m`, where `\r`, U+2028 and U+2029 end a line too.
    static CLOSE: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(r"(?:\A|[\n\r\x{2028}\x{2029}])(---[ \t]*)(?:\z|[\n\r\x{2028}\x{2029}])")
    });
    static PATHS: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^paths[ \t]*:"));
    static ITEM: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"^[ \t]+-[ \t]+({}*)$", js::DOT)));
    static BLANK: LazyLock<regex::Regex> = LazyLock::new(|| re(&format!(r"^{}*#", js::WS)));
    let text = src.strip_prefix('\u{feff}').unwrap_or(src);
    let whole = |body: &str, paths| Front {
        body: body.to_string(),
        paths,
    };
    let Some(open) = OPEN.find(text) else {
        return Ok(whole(text, Vec::new()));
    };
    let rest = text.get(open.end()..).unwrap_or_default();
    let close = CLOSE
        .captures(rest)
        .and_then(|c| c.get(1))
        .ok_or(texts::FM_OPEN)?;
    let head = rest.get(..close.start()).unwrap_or_default();
    let after = rest.get(close.end()..).unwrap_or_default();
    let body = after
        .strip_prefix("\r\n")
        .or_else(|| after.strip_prefix('\n'))
        .unwrap_or(after);
    let lines: Vec<&str> = head
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let Some(idx) = lines.iter().position(|l| PATHS.is_match(l)) else {
        return Ok(whole(body, Vec::new()));
    };
    let line = lines.get(idx).copied().unwrap_or_default();
    let after = PATHS.find(line).map_or(0, |m| m.end());
    let inline = js::trim(line.get(after..).unwrap_or_default());
    let mut items: Vec<String> = Vec::new();
    if inline.is_empty() {
        for l in lines.iter().skip(idx + 1) {
            if js::trim(l).is_empty() || BLANK.is_match(l) {
                continue;
            }
            let Some(m) = ITEM.captures(l) else {
                if l.starts_with([' ', '\t']) {
                    return Err(texts::FM_NOT_LIST);
                }
                break;
            };
            items.push(unquote(&m[1]));
        }
    } else if let Some(list) = inline.strip_prefix('[') {
        let list = list.strip_suffix(']').ok_or(texts::FM_LIST_OPEN)?;
        items = split_top(list).iter().map(|s| unquote(s)).collect();
    } else if inline.starts_with(['|', '>', '{', '&', '*', '!']) {
        return Err(texts::FM_NOT_LIST);
    } else {
        items = split_top(inline).iter().map(|s| unquote(s)).collect();
    }
    let items: Vec<String> = items
        .iter()
        .map(|s| js::trim(s).to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if items.iter().any(|s| s.contains('\0')) {
        return Err(texts::FM_CONTROL);
    }
    let paths = items
        .into_iter()
        .take(MAX_PATTERNS_PER_RULE)
        .filter(|s| js::len(s) <= MAX_PATTERN_LENGTH)
        .collect();
    Ok(whole(body, paths))
}

fn collect(
    dir: &str,
    guard: &LinkGuard,
    depth: u32,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
    skipped: &mut Vec<(String, String)>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(real) = realpath_sync(dir) else {
        return;
    };
    if !guard.allows(dir) || !visited.insert(real) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_by(|a, b| js::cmp_utf16(a, b));
    for name in names {
        let path = join(dir, &name);
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !guard.allows(&path) {
            if name.ends_with(".md") || meta.is_dir() {
                skipped.push((path, texts::RULE_OUTSIDE.to_string()));
            }
            continue;
        }
        if meta.is_dir() {
            collect(&path, guard, depth + 1, visited, out, skipped);
        } else if meta.is_file() && name.ends_with(".md") {
            out.push(path);
        }
    }
}

/// The rules of `.claude/rules`. `None` when a file they import could not be
/// read: the original throws there.
pub fn resolve_rules(root: &str) -> Option<Rules> {
    let (rules, failed) = walk_rules(root);
    (!failed).then_some(rules)
}

/// The rules that apply only to some files.
pub fn resolve_scoped_rules(root: &str) -> Vec<Rule> {
    walk_rules(root).0.scoped
}

fn walk_rules(root: &str) -> (Rules, bool) {
    let mut out = Rules::default();
    let mut failed = false;
    let guard = LinkGuard::new(root);
    let mut files = Vec::new();
    collect(
        &join(root, ".claude/rules"),
        &guard,
        0,
        &mut HashSet::new(),
        &mut files,
        &mut out.skipped,
    );
    files.sort_by(|a, b| js::cmp_utf16(a, b));
    let over = files.split_off(files.len().min(MAX_RULE_FILES));
    for path in files {
        let body = fs::metadata(&path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= MAX_RULE_BYTES)
            .and_then(|_| read(&path));
        let Some(body) = body else {
            out.skipped.push((path, texts::RULE_UNREADABLE.to_string()));
            continue;
        };
        let front = match parse_frontmatter(&body) {
            Ok(front) => front,
            Err(why) => {
                out.skipped.push((path, why.to_string()));
                continue;
            }
        };
        let real = realpath_sync(&path).ok().filter(|_| guard.allows(&path));
        let Some(real) = real else {
            out.skipped.push((path, texts::RULE_OUTSIDE.to_string()));
            continue;
        };
        // Each rule's imports are judged on their own.
        let imports = LinkGuard::new(root);
        let mut walk = Walk::new(&imports);
        walk.seen.insert(real);
        let text = expand(&front.body, &path, &mut walk, 0);
        failed |= walk.failed;
        let rule = Rule {
            path,
            text,
            patterns: front.paths,
        };
        if rule.patterns.is_empty() {
            out.always.push(rule);
        } else {
            out.scoped.push(rule);
        }
    }
    let cap = MAX_RULE_FILES.to_string();
    let why = fill(texts::RULE_TOO_MANY, &[&cap]);
    out.skipped
        .extend(over.into_iter().map(|p| (p, why.clone())));
    (out, failed)
}

struct Group {
    start: usize,
    end: usize,
    commas: Vec<usize>,
}

/// The leftmost `{a,b}` of a pattern.
fn find_group(s: &[char]) -> Option<Group> {
    let mut open: Vec<Group> = Vec::new();
    let mut found: Option<Group> = None;
    for (i, ch) in s.iter().enumerate() {
        match ch {
            '{' => open.push(Group {
                start: i,
                end: i,
                commas: Vec::new(),
            }),
            ',' => {
                if let Some(g) = open.last_mut() {
                    g.commas.push(i);
                }
            }
            '}' => {
                if let Some(g) = open.pop()
                    && !g.commas.is_empty()
                    && found.as_ref().is_none_or(|f| g.start < f.start)
                {
                    found = Some(Group { end: i, ..g });
                }
            }
            _ => {}
        }
    }
    found
}

fn expand_one(pattern: &str, budget: usize) -> Option<Vec<String>> {
    let mut results: Vec<Vec<char>> = vec![pattern.chars().collect()];
    for _ in 0..16 {
        let mut next = Vec::new();
        let mut changed = false;
        for r in &results {
            let Some(g) = find_group(r) else {
                next.push(r.clone());
                continue;
            };
            changed = true;
            let cuts: Vec<usize> = [g.start]
                .into_iter()
                .chain(g.commas)
                .chain([g.end])
                .collect();
            for pair in cuts.windows(2) {
                let [from, to] = pair else { continue };
                let parts = [r.get(..g.start), r.get(from + 1..*to), r.get(g.end + 1..)];
                next.push(parts.into_iter().flatten().flatten().copied().collect());
                if next.len() > budget {
                    return None;
                }
            }
        }
        results = next;
        if !changed {
            return Some(
                results
                    .into_iter()
                    .map(|r| r.into_iter().collect())
                    .collect(),
            );
        }
    }
    None
}

fn expand_braces(patterns: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut budget = MAX_BRACE_PATTERNS;
    for p in patterns {
        match p.contains('{').then(|| expand_one(p, budget)).flatten() {
            Some(expanded) => {
                budget -= expanded.len();
                out.extend(expanded);
            }
            None => out.push(p.clone()),
        }
    }
    out
}

/// A class as JavaScript reads it: `a-z` is a range, any other `-` is itself.
/// Spelled in code points, so no character means something else to the engine.
fn class_regex(class: &[char], negated: bool) -> String {
    let hex = |c: char| format!("\\x{{{:x}}}", u32::from(c));
    let mut out = String::new();
    let mut i = 0;
    while let Some(&from) = class.get(i) {
        match (class.get(i + 1), class.get(i + 2)) {
            (Some('-'), Some(&to)) => {
                // A range that runs backwards fails to compile, as there.
                out.push_str(&format!("{}-{}", hex(from), hex(to)));
                i += 3;
            }
            _ => {
                out.push_str(&hex(from));
                i += 1;
            }
        }
    }
    match (out.is_empty(), negated) {
        (true, true) => "(?s:.)".to_string(),
        (false, true) => format!("[^{out}]"),
        (_, false) => format!("[{out}]"),
    }
}

fn glob_to_regex(pattern: &str) -> Option<regex::Regex> {
    const ANY: &str = r"[^\n\r\x{2028}\x{2029}]";
    let p = js::trim(pattern);
    if p.is_empty() || p.split('/').any(|s| s == "..") {
        return None;
    }
    let anchored = p.contains('/');
    let mut p = p.trim_start_matches('/').to_string();
    if p.ends_with('/') {
        p.push_str("**");
    }
    let p: Vec<char> = p.chars().collect();
    let literal = |c: char| regex::escape(c.encode_utf8(&mut [0; 4]));
    let mut out = String::new();
    let mut i = 0;
    while let Some(&ch) = p.get(i) {
        match ch {
            '*' if p.get(i + 1) == Some(&'*') => {
                let at_start = i == 0 || p.get(i - 1) == Some(&'/');
                i += 1;
                if p.get(i + 1) == Some(&'/') && at_start {
                    i += 1;
                    out.push_str(&format!("(?:{ANY}*/)?"));
                } else {
                    out.push_str(&format!("{ANY}*"));
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => {
                let end = i + 2 + p.get(i + 2..)?.iter().position(|c| *c == ']')?;
                let mut class: &[char] = p.get(i + 1..end)?;
                let negated = matches!(class.first(), Some('!' | '^'));
                if negated {
                    class = class.get(1..)?;
                }
                if class.iter().any(|c| matches!(c, '\\' | ']')) {
                    return None;
                }
                out.push_str(&class_regex(class, negated));
                i = end;
            }
            '\\' if i + 1 < p.len() => {
                i += 1;
                out.push_str(&literal(*p.get(i)?));
            }
            c => out.push_str(&literal(c)),
        }
        i += 1;
    }
    let lead = if anchored {
        String::new()
    } else {
        format!("(?:{ANY}*/)?")
    };
    regex::Regex::new(&format!("^{lead}{out}$")).ok()
}

pub fn rule_matches(patterns: &[String], rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with("../") || rel.starts_with('/') {
        return false;
    }
    expand_braces(patterns)
        .iter()
        .any(|p| glob_to_regex(p).is_some_and(|re| re.is_match(rel)))
}
