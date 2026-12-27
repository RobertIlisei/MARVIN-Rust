//! What a shell command reads (`bash-search.ts`), and the shell call hidden in
//! another tool (`job-gate.ts`).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use marvin_base::js;
use marvin_files::nodefs::extname;
use marvin_policy::shell_words::{split_stages, stage_words};
use serde_json::Value;

use crate::posix;
use crate::util::{fancy, re};

const SOURCE_EXTENSIONS: [&str; 27] = [
    ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".swift", ".py", ".go", ".rs", ".c", ".cc",
    ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx", ".java", ".kt", ".kts", ".rb", ".ex", ".exs",
    ".cs", ".m", ".mm",
];
const SEARCH_COMMANDS: [&str; 9] = [
    "rg", "grep", "egrep", "fgrep", "ack", "ag", "find", "fd", "ripgrep",
];
const READ_TOOLS: [&str; 9] = [
    "cat", "nl", "less", "more", "bat", "head", "tail", "sed", "awk",
];
const EXCLUDED_DIRS: [&str; 20] = [
    "node_modules",
    ".git",
    "graphify-out",
    "dist",
    "build",
    ".next",
    ".turbo",
    "target",
    "coverage",
    "test-results",
    "playwright-report",
    "blob-report",
    ".venv",
    "venv",
    "__pycache__",
    ".build",
    "DerivedData",
    ".gradle",
    ".pytest_cache",
    ".cache",
];
const PREFIX_WORDS: [&str; 12] = [
    "do", "then", "else", "{", "(", "!", "time", "command", "sudo", "nohup", "exec", "builtin",
];
const NON_SOURCE_TYPES: [&str; 14] = [
    "md", "markdown", "json", "yaml", "yml", "toml", "txt", "log", "html", "css", "csv", "xml",
    "sql", "sh",
];
pub const NARROW_READ_MAX_LINES: f64 = 200.0;

fn base_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or_default()
}

fn is_source_ext(ext: &str) -> bool {
    SOURCE_EXTENSIONS.contains(&ext)
}

pub fn is_source_file(target: &str) -> bool {
    is_source_ext(&extname(target).to_lowercase())
}

pub fn is_inside_cwd(cwd: &str, target: &str) -> bool {
    posix::inside(cwd, target).is_some()
}

/// `slice(0, max - 1) + "…"` of a string over `max` units.
pub fn truncate(s: &str, max: usize) -> String {
    if js::len(s) <= max {
        s.to_string()
    } else {
        format!("{}…", js::slice_to(s, max - 1))
    }
}

fn words_of(text: &str) -> Vec<&str> {
    text.split(js::is_ws).filter(|w| !w.is_empty()).collect()
}

/// The first search the command runs inside the project, as the refusal names it.
pub fn bash_search_target(input: &Value, cwd: &str) -> Option<String> {
    let command = input.get("command").and_then(Value::as_str).unwrap_or("");
    static LIST: LazyLock<regex::Regex> = LazyLock::new(|| re(r"&&|\|\||;|\n"));
    static ENV: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[A-Z_][A-Z0-9_]*="));
    if js::trim(command).is_empty() {
        return None;
    }
    for list in LIST.split(command) {
        let raw = list.split('|').next().unwrap_or_default();
        let words = words_of(raw);
        if words.is_empty() {
            continue;
        }
        let mut i = if words.first() == Some(&"cd") { 2 } else { 0 };
        while words
            .get(i)
            .is_some_and(|w| ENV.is_match(w) || *w == "command" || *w == "sudo")
        {
            i += 1;
        }
        let head = base_name(words.get(i).copied().unwrap_or_default());
        if !SEARCH_COMMANDS.contains(&head) {
            continue;
        }
        let args: Vec<&str> = words
            .iter()
            .skip(i + 1)
            .filter(|w| !w.starts_with('-'))
            .copied()
            .collect();
        let pathish = if head == "find" {
            args.first().copied()
        } else {
            args.iter()
                .skip(1)
                .find(|a| a.contains('/') || **a == "." || **a == "..")
                .copied()
        };
        let target = pathish.unwrap_or(cwd);
        let resolved = if target == "." || target == ".." {
            cwd
        } else {
            target
        };
        if is_inside_cwd(cwd, resolved) {
            return Some(format!("{head} {}", truncate(js::trim(raw), 60)));
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Search,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Access {
    pub kind: Kind,
    pub tool: String,
    pub files: Vec<String>,
    pub dirs: Vec<String>,
    pub narrow: bool,
    pub lines: Option<f64>,
    pub segment: String,
}

fn strip_heredocs(command: &str) -> String {
    static OPEN: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy(&format!(
            r#"<<-?{ws}*(['"]?)([A-Za-z_][A-Za-z0-9_]*)\1"#,
            ws = js::WS
        ))
    });
    let mut out: Vec<&str> = Vec::new();
    let mut pending: std::collections::VecDeque<String> = Default::default();
    for line in command.split('\n') {
        if let Some(end) = pending.front() {
            if js::trim(line.trim_start_matches('\t')) == end {
                pending.pop_front();
            }
            continue;
        }
        out.push(line);
        pending.extend(
            OPEN.captures_iter(line)
                .map_while(Result::ok)
                .filter_map(|c| c.get(2).map(|m| m.as_str().to_string())),
        );
    }
    out.join("\n")
}

struct Redirected {
    words: Vec<String>,
    heredoc: bool,
    writes: bool,
}

fn drop_redirections(words: &[String]) -> Redirected {
    static HERE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]*<<-?"));
    static HERE_ALONE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]*<<-?$"));
    static BARE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^([0-9]*|&)>>?(&[0-9]+)?$"));
    static BARE_IN: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]*<$"));
    static TO_FD: LazyLock<regex::Regex> = LazyLock::new(|| re(r"&[0-9]+$"));
    static OUT: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"^([0-9]*|&)>>?[^{}]", js::WS)));
    static DUP: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]*>&[0-9]+$"));
    static IN: LazyLock<regex::Regex> = LazyLock::new(|| re(&format!(r"^[0-9]*<[^{}]", js::WS)));
    let mut r = Redirected {
        words: Vec::new(),
        heredoc: false,
        writes: false,
    };
    let mut i = 0;
    while let Some(w) = words.get(i) {
        i += 1;
        if HERE.is_match(w) || w == "<<<" {
            r.heredoc = true;
            if HERE_ALONE.is_match(w) || w == "<<<" {
                i += 1;
            }
        } else if BARE.is_match(w) || BARE_IN.is_match(w) {
            let to_fd = TO_FD.is_match(w);
            if w.contains('>') && !to_fd {
                r.writes = true;
            }
            if !to_fd {
                i += 1;
            }
        } else if OUT.is_match(w) {
            if !DUP.is_match(w) {
                r.writes = true;
            }
        } else if !IN.is_match(w) {
            r.words.push(w.clone());
        }
    }
    r
}

fn ext_of(p: &str) -> String {
    extname(p.trim_end_matches(['*', '?'])).to_lowercase()
}

fn in_excluded_dir(path: &str) -> bool {
    path.split('/')
        .any(|seg| EXCLUDED_DIRS.contains(&seg) || seg == "out")
}

fn resolve_from(dir: &str, p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
        return posix::join(&home, p.get(1..).unwrap_or_default());
    }
    if p.starts_with('/') {
        p.to_string()
    } else {
        posix::join(dir, p)
    }
}

enum Operand {
    File(String),
    Dir(String),
}

fn is_glob(c: char) -> bool {
    matches!(c, '*' | '?' | '[' | '{')
}

fn classify_operand(abs: &str, root: &str) -> Option<Operand> {
    let rel = posix::inside(root, abs)?;
    if in_excluded_dir(&rel) {
        return None;
    }
    let ext = ext_of(abs);
    if abs.contains(is_glob) {
        if !ext.is_empty() && !is_source_ext(&ext) {
            return None;
        }
        let fixed: Vec<&str> = abs
            .split('/')
            .take_while(|s| !s.contains(is_glob))
            .collect();
        let dir = fixed.join("/");
        return Some(Operand::Dir(if dir.is_empty() { "/".into() } else { dir }));
    }
    if ext.is_empty() {
        Some(Operand::Dir(abs.to_string()))
    } else {
        is_source_ext(&ext).then(|| Operand::File(abs.to_string()))
    }
}

fn restricts_to_non_source(globs: &[String], types: &[String]) -> bool {
    static INNER: LazyLock<regex::Regex> = LazyLock::new(|| re(r"\{([^}]*)\}"));
    if globs.is_empty() && types.is_empty() {
        return false;
    }
    let globs_ok = globs.iter().all(|v| {
        let cleaned = v.strip_prefix('!').unwrap_or(v);
        if cleaned.contains('{') {
            let inner = INNER
                .captures(cleaned)
                .and_then(|c| c.get(1))
                .map_or("", |m| m.as_str());
            return inner
                .split(',')
                .all(|e| !is_source_ext(&format!(".{}", e.strip_prefix('.').unwrap_or(e))));
        }
        let ext = ext_of(cleaned.strip_suffix('}').unwrap_or(cleaned));
        !ext.is_empty() && !is_source_ext(&ext)
    });
    globs_ok
        && types
            .iter()
            .all(|t| NON_SOURCE_TYPES.contains(&t.to_lowercase().as_str()))
}

fn parse_count(v: &str, tool: &str, bytes: bool) -> Option<f64> {
    // A byte slice is never a whole file in practice.
    if bytes {
        return Some(1.0);
    }
    if (tool == "tail" && v.starts_with('+')) || (tool == "head" && v.starts_with('-')) {
        return None;
    }
    let n = js::number(v.strip_prefix(['+', '-']).unwrap_or(v));
    n.is_finite().then_some(n)
}

struct HeadTail {
    lines: Option<f64>,
    follow: bool,
    operands: Vec<String>,
}

fn head_tail_lines(tool: &str, args: &[String]) -> HeadTail {
    static LONG: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"^--(lines|bytes)=({}+)$", js::DOT)));
    static SHORT: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"^-([nc])({}+)$", js::DOT)));
    static NUMBER: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-[0-9]+$"));
    let mut r = HeadTail {
        lines: Some(10.0),
        follow: false,
        operands: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if matches!(a, "-f" | "-F" | "--follow") {
            r.follow = true;
        } else if matches!(a, "-n" | "--lines" | "-c" | "--bytes") {
            let v = it.next().map_or("", String::as_str);
            r.lines = parse_count(v, tool, a.starts_with("-c") || a == "--bytes");
        } else if let Some(m) = LONG.captures(a) {
            r.lines = parse_count(&m[2], tool, &m[1] == "bytes");
        } else if let Some(m) = SHORT.captures(a) {
            r.lines = parse_count(&m[2], tool, &m[1] == "c");
        } else if NUMBER.is_match(a) {
            r.lines = Some(js::number(&a[1..]));
        } else if !a.starts_with('-') {
            r.operands.push(a.to_string());
        }
    }
    r
}

fn sed_range_lines(script: &str) -> Option<f64> {
    static QUIT: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]*q$"));
    static RANGE: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&format!(
            r"^([0-9]+){ws}*,{ws}*([0-9]+){ws}*p$",
            ws = js::WS
        ))
    });
    static PLUS: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&format!(
            r"^([0-9]+){ws}*,{ws}*\+([0-9]+){ws}*p$",
            ws = js::WS
        ))
    });
    static ONE: LazyLock<regex::Regex> = LazyLock::new(|| re(&format!(r"^[0-9]+{}*p$", js::WS)));
    let mut total = 0.0;
    let mut printed = false;
    for p in script
        .split([';', '\n'])
        .map(js::trim)
        .filter(|p| !p.is_empty())
    {
        if QUIT.is_match(p) {
            continue;
        }
        if let Some(m) = RANGE.captures(p) {
            total += f64::max(0.0, js::number(&m[2]) - js::number(&m[1]) + 1.0);
        } else if let Some(m) = PLUS.captures(p) {
            total += js::number(&m[2]) + 1.0;
        } else if ONE.is_match(p) {
            total += 1.0;
        } else {
            return None;
        }
        printed = true;
    }
    printed.then_some(total)
}

fn awk_range_lines(script: &str) -> Option<f64> {
    static BOTH: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"^NR>(=?)([0-9]+)&&NR<(=?)([0-9]+)(\{print\}?|\{print\$0\})?$"));
    static PAIR: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"^NR==([0-9]+),NR==([0-9]+)(\{print\}?|\{print\$0\})?$"));
    let s: String = script.chars().filter(|c| !js::is_ws(*c)).collect();
    let group = |m: &regex::Captures, i: usize| m.get(i).map_or("", |g| g.as_str()).to_string();
    if let Some(m) = BOTH.captures(&s) {
        let lo = js::number(&group(&m, 2)) + if group(&m, 1).is_empty() { 1.0 } else { 0.0 };
        let hi = js::number(&group(&m, 4)) - if group(&m, 3).is_empty() { 1.0 } else { 0.0 };
        return Some(f64::max(0.0, hi - lo + 1.0));
    }
    PAIR.captures(&s)
        .map(|m| f64::max(0.0, js::number(&m[2]) - js::number(&m[1]) + 1.0))
}

struct Walk<'a> {
    root: &'a str,
    dir: String,
    searched_tree: bool,
    out: Vec<Access>,
}

impl Walk<'_> {
    fn sort(
        &self,
        ops: &[String],
        loop_vars: &HashMap<String, Vec<String>>,
    ) -> (Vec<String>, Vec<String>) {
        static VAR: LazyLock<regex::Regex> =
            LazyLock::new(|| re(r"^\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?$"));
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        for word in ops {
            let expanded: Vec<&str> = match VAR.captures(word) {
                Some(v) => loop_vars
                    .get(&v[1])
                    .map(|l| l.iter().map(String::as_str).collect())
                    .unwrap_or_default(),
                None => vec![word.as_str()],
            };
            for op in expanded {
                if op.is_empty() || op == "-" || op.starts_with('$') {
                    continue;
                }
                match classify_operand(&resolve_from(&self.dir, op), self.root) {
                    Some(Operand::File(f)) => files.push(f),
                    Some(Operand::Dir(d)) => dirs.push(d),
                    None => {}
                }
            }
        }
        (files, dirs)
    }
}

/// The source reads and searches a command makes inside `root`.
pub fn classify_bash_source_access(command: &str, session_cwd: &str, root: &str) -> Vec<Access> {
    static ASSIGN: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[A-Za-z_][A-Za-z0-9_]*="));
    static LISTS_TREE: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(&format!(
            r"^(git{ws}+ls-files|find|fd|rg{ws}+-l|rg{ws}+--files|grep{ws}+-[a-zA-Z]*l)",
            ws = js::WS
        ))
    });
    static XARGS_VALUE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-(n|I|L|P|s|d|E)$"));
    static QUIET: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-[a-zA-Z]*n[a-zA-Z]*$"));
    static SLASHED: LazyLock<regex::Regex> = LazyLock::new(|| re(&format!(r"^/{}*/p$", js::DOT)));
    static EXTENSION: LazyLock<regex::Regex> = LazyLock::new(|| re(r"\.[A-Za-z0-9]+$"));
    static LONG_EQ: LazyLock<regex::Regex> =
        LazyLock::new(|| re(&format!(r"^(--[a-z-]+)=({}*)$", js::DOT)));
    static RECURSIVE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-[a-zA-Z]*[rR][a-zA-Z]*$"));
    static CLUSTER: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^-[a-zA-Z]*[efmABC]$"));
    let value_flags: HashSet<&str> = [
        "-e",
        "--regexp",
        "-f",
        "--file",
        "-m",
        "--max-count",
        "-A",
        "--after-context",
        "-B",
        "--before-context",
        "-C",
        "--context",
        "-g",
        "--glob",
        "--iglob",
        "-t",
        "--type",
        "-T",
        "--type-not",
        "--include",
        "--exclude",
        "--exclude-dir",
        "-M",
        "--max-columns",
        "-j",
        "--threads",
        "--color",
        "--colors",
        "-E",
        "--encoding",
        "--max-depth",
        "--maxdepth",
        "-d",
        "--sort",
        "--sortr",
        "--type-add",
        "--ignore-file",
        "--pre",
        "--pre-glob",
    ]
    .into();

    if js::trim(command).is_empty() {
        return Vec::new();
    }
    let mut w = Walk {
        root,
        dir: session_cwd.to_string(),
        searched_tree: false,
        out: Vec::new(),
    };
    let mut loop_vars: HashMap<String, Vec<String>> = HashMap::new();

    for stage in split_stages(&strip_heredocs(command)) {
        let Redirected {
            words,
            heredoc,
            writes,
        } = drop_redirections(&stage_words(&stage.text));
        let skip = words
            .iter()
            .take_while(|x| PREFIX_WORDS.contains(&x.as_str()) || ASSIGN.is_match(x))
            .count();
        let head = base_name(words.get(skip).map_or("", String::as_str)).to_string();
        let mut args: Vec<String> = words.iter().skip(skip + 1).cloned().collect();

        if head == "cd" {
            if let Some(target) = args.first().filter(|t| !t.is_empty() && *t != "-") {
                w.dir = resolve_from(&w.dir, target);
            }
            continue;
        }
        if head == "for" {
            if let Some(var) = args.first().filter(|v| !v.is_empty())
                && args.iter().position(|a| a == "in") == Some(1)
            {
                loop_vars.insert(var.clone(), args.iter().skip(2).cloned().collect());
            }
            continue;
        }

        let mut tool = head;
        let mut via_xargs = false;
        if tool == "xargs" {
            let mut j = 0;
            while let Some(a) = args.get(j).filter(|a| a.starts_with('-')) {
                if XARGS_VALUE.is_match(a) {
                    j += 1;
                }
                j += 1;
            }
            tool = base_name(args.get(j).map_or("", String::as_str)).to_string();
            args = args.into_iter().skip(j + 1).collect();
            via_xargs = true;
        }
        let tool = tool.as_str();

        let is_read = READ_TOOLS.contains(&tool);
        let is_search = SEARCH_COMMANDS.contains(&tool);
        if !is_read && !is_search {
            w.searched_tree = stage.pipe_index == 0 && LISTS_TREE.is_match(&stage.text);
            continue;
        }
        if stage.pipe_index > 0 && !via_xargs {
            continue;
        }
        // `cat <<EOF > x` writes; it reads nothing from the tree.
        if heredoc {
            continue;
        }

        let segment = truncate(&stage.text, 120);
        let push = |w: &mut Walk,
                    kind: Kind,
                    files: Vec<String>,
                    dirs: Vec<String>,
                    narrow: bool,
                    lines: Option<f64>| {
            if files.is_empty() && dirs.is_empty() {
                return;
            }
            if stage.pipe_index == 0 && kind == Kind::Search {
                w.searched_tree = true;
            }
            w.out.push(Access {
                kind,
                tool: tool.to_string(),
                files,
                dirs,
                narrow,
                lines,
                segment: segment.clone(),
            });
        };
        let kind_of = if is_search { Kind::Search } else { Kind::Read };

        if via_xargs {
            if w.searched_tree
                && posix::inside(root, &w.dir).is_some_and(|rel| !in_excluded_dir(&rel))
            {
                let dirs = vec![w.dir.clone()];
                push(&mut w, kind_of, Vec::new(), dirs, false, None);
            }
            continue;
        }

        if tool == "sed" {
            if args
                .iter()
                .any(|a| a.starts_with("-i") || a.starts_with("--in-place"))
            {
                continue;
            }
            let quiet = args
                .iter()
                .any(|a| a == "-n" || a == "--quiet" || a == "--silent" || QUIET.is_match(a));
            let mut scripts: Vec<String> = Vec::new();
            let mut ops: Vec<String> = Vec::new();
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if a == "-e" || a == "--expression" {
                    scripts.push(it.next().cloned().unwrap_or_default());
                } else if a == "-f" {
                    it.next();
                } else if !a.starts_with('-') {
                    ops.push(a.clone());
                }
            }
            if scripts.is_empty() && !ops.is_empty() {
                scripts.push(ops.remove(0));
            }
            let (files, _) = w.sort(&ops, &loop_vars);
            if files.is_empty() {
                continue;
            }
            let script = scripts.join(";");
            let range = if quiet {
                sed_range_lines(&script)
            } else {
                None
            };
            if let Some(n) = range {
                push(
                    &mut w,
                    Kind::Read,
                    files,
                    Vec::new(),
                    n <= NARROW_READ_MAX_LINES,
                    Some(n),
                );
            } else if quiet && SLASHED.is_match(js::trim(&script)) {
                push(&mut w, Kind::Search, files, Vec::new(), false, None);
            } else {
                push(&mut w, Kind::Read, files, Vec::new(), false, None);
            }
            continue;
        }

        if tool == "head" || tool == "tail" {
            let h = head_tail_lines(tool, &args);
            if h.follow {
                continue;
            }
            let (files, _) = w.sort(&h.operands, &loop_vars);
            let lines = h.lines.filter(|n| *n <= NARROW_READ_MAX_LINES);
            push(
                &mut w,
                Kind::Read,
                files,
                Vec::new(),
                lines.is_some(),
                lines,
            );
            continue;
        }

        if tool == "awk" {
            let mut ops: Vec<String> = Vec::new();
            let mut script: Option<String> = None;
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if matches!(a.as_str(), "-F" | "-v" | "-f") {
                    if a == "-f" {
                        script = Some(String::new());
                    }
                    it.next();
                } else if !a.starts_with('-') {
                    if script.is_none() {
                        script = Some(a.clone());
                    } else {
                        ops.push(a.clone());
                    }
                }
            }
            let (files, _) = w.sort(&ops, &loop_vars);
            let script = script.unwrap_or_default();
            if let Some(n) = awk_range_lines(&script) {
                push(
                    &mut w,
                    Kind::Read,
                    files,
                    Vec::new(),
                    n <= NARROW_READ_MAX_LINES,
                    Some(n),
                );
            } else if js::trim(&script).starts_with('/') {
                push(&mut w, Kind::Search, files, Vec::new(), false, None);
            } else {
                push(&mut w, Kind::Read, files, Vec::new(), false, None);
            }
            continue;
        }

        if is_read {
            let ops: Vec<String> = args
                .iter()
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .collect();
            if writes && ops.is_empty() {
                continue;
            }
            let (files, _) = w.sort(&ops, &loop_vars);
            push(&mut w, Kind::Read, files, Vec::new(), false, None);
            continue;
        }

        if tool == "find" || tool == "fd" {
            let mut ops: Vec<String> = Vec::new();
            let mut names: Vec<String> = Vec::new();
            if tool == "find" {
                let mut k = 0;
                while let Some(a) = args
                    .get(k)
                    .filter(|a| !a.starts_with('-') && *a != "(" && *a != "!")
                {
                    ops.push(a.clone());
                    k += 1;
                }
                let mut it = args.iter().skip(k);
                while let Some(a) = it.next() {
                    if matches!(a.as_str(), "-name" | "-iname" | "-path" | "-ipath") {
                        names.push(it.next().cloned().unwrap_or_default());
                    }
                }
                if ops.is_empty() {
                    ops.push(".".into());
                }
            } else {
                let pos = args.iter().filter(|a| !a.starts_with('-')).nth(1);
                let mut it = args.iter();
                while let Some(a) = it.next() {
                    if a == "-e" || a == "--extension" {
                        names.push(format!("*.{}", it.next().map_or("", String::as_str)));
                    }
                }
                ops.push(pos.cloned().unwrap_or_else(|| ".".into()));
            }
            let dotted: Vec<String> = names
                .iter()
                .filter(|n| EXTENSION.is_match(n))
                .cloned()
                .collect();
            if !names.is_empty()
                && restricts_to_non_source(&dotted, &[])
                && dotted.len() == names.len()
            {
                continue;
            }
            let (files, dirs) = w.sort(&ops, &loop_vars);
            push(&mut w, Kind::Search, files, dirs, false, None);
            continue;
        }

        // grep, rg and friends.
        let is_rg = tool == "rg" || tool == "ripgrep";
        let walks_by_itself = is_rg || tool == "ag" || tool == "ack";
        let mut globs: Vec<String> = Vec::new();
        let mut types: Vec<String> = Vec::new();
        let mut positional: Vec<String> = Vec::new();
        let mut pattern_given = false;
        let mut recursive = walks_by_itself;
        let mut k = 0;
        while let Some(a) = args.get(k) {
            let a = a.as_str();
            let next = || args.get(k + 1).cloned().unwrap_or_default();
            let mut takes = 0;
            if a == "--" {
                positional.extend(args.iter().skip(k + 1).cloned());
                break;
            }
            if let Some(m) = LONG_EQ.captures(a) {
                let (flag, value) = (&m[1], m[2].to_string());
                if matches!(flag, "--include" | "--glob" | "--iglob") {
                    globs.push(value);
                } else if flag == "--type" {
                    types.push(value);
                } else if flag == "--regexp" {
                    pattern_given = true;
                }
            } else if matches!(a, "-e" | "--regexp" | "-f" | "--file") {
                pattern_given = true;
                takes = 1;
            } else if matches!(a, "-g" | "--glob" | "--iglob" | "--include") {
                globs.push(next());
                takes = 1;
            } else if a == "-t" || a == "--type" {
                types.push(next());
                takes = 1;
            } else if a == "-E" && !is_rg {
                // grep's extended-regex switch.
            } else if value_flags.contains(a) {
                takes = 1;
            } else {
                if RECURSIVE.is_match(a) || a == "--recursive" || a == "--dereference-recursive" {
                    recursive = true;
                }
                if CLUSTER.is_match(a) && a.len() > 2 {
                    if a.ends_with('e') || a.ends_with('f') {
                        pattern_given = true;
                        takes = 1;
                    } else if a.ends_with(['m', 'A', 'B', 'C']) {
                        takes = 1;
                    }
                } else if !a.starts_with('-') {
                    positional.push(a.to_string());
                }
            }
            k += 1 + takes;
        }
        let mut ops: Vec<String> = positional
            .into_iter()
            .skip(usize::from(!pattern_given))
            .collect();
        if restricts_to_non_source(&globs, &types) {
            continue;
        }
        if ops.is_empty() {
            if !recursive || walks_by_itself {
                continue;
            }
            ops.push(".".into());
        }
        let (files, dirs) = w.sort(&ops, &loop_vars);
        push(&mut w, Kind::Search, files, dirs, false, None);
    }
    w.out
}

pub const BACKGROUND_JOB_TOOL: &str = "mcp__marvin-control__run_background_job";

pub struct ShellCall {
    pub command: String,
    pub description: String,
}

/// The shell call behind a background job, `Monitor` or `PowerShell`.
pub fn as_shell_call(tool_name: &str, input: &Value) -> Option<ShellCall> {
    static DETACHER: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy(&format!(
            r"((?:^|[;&|(\n])[ \t]*(?:(?:then|do|else|exec|env|time)[ \t]+|[A-Za-z_][0-9A-Za-z_]*=[^{ws}]*[ \t]+)*)(?:/(?:usr/)?bin/)?(?:nohup|setsid|disown)(?![^{ws};&|)])[ \t]*",
            ws = js::WS
        ))
    });
    static AMPERSAND: LazyLock<fancy_regex::Regex> =
        LazyLock::new(|| fancy(r"(?<![&>])&(?=[ \t]*(?:\z|[\n\r\x{2028}\x{2029}#]))"));
    let job = tool_name == BACKGROUND_JOB_TOOL;
    let command = input.get("command").and_then(Value::as_str);
    let named = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default();
    if !job && !(matches!(tool_name, "Monitor" | "PowerShell") && command.is_some()) {
        return None;
    }
    let text = command.unwrap_or_default();
    if !job {
        return Some(ShellCall {
            command: text.to_string(),
            description: format!("{tool_name}: {}", named("description")),
        });
    }
    let text = DETACHER.replace_all(text, "$1");
    Some(ShellCall {
        command: AMPERSAND.replace_all(&text, ";").into_owned(),
        description: format!("Background job: {}", named("reason")),
    })
}
