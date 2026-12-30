//! The facts of a project's memory: read, ranked against a question, matched
//! to a file or to a failure, and checked against the files they name
//! (ADR-0157).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use marvin_base::{fsx, js};
use regex::Regex;

/// How many files a fact is held to.
const MAX_FILES: usize = 8;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Longer texts are not split into words to the end.
const MAX_WORDS: usize = 4000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Fact {
    pub slug: String,
    pub name: String,
    pub hook: String,
    pub kind: String,
    /// Of a tried approach: `worked`, `did-not-work` or `partly`.
    pub outcome: Option<String>,
    pub tried_for: Option<String>,
    pub source: Option<String>,
    /// The day it was written, when the file says so.
    pub date: Option<String>,
    /// The files it named that were there when it was written.
    pub files: Vec<String>,
    pub body: String,
}

/// The text of an ordinary file of a sane size. The path can come from the
/// repository, where a link may lead to something that never ends.
fn small_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_BYTES).then(|| fsx::read_text(path).ok())?
}

pub fn memory_dir(work_dir: &Path) -> PathBuf {
    work_dir.join(".marvin").join("memory")
}

/// The first `key: value` line, wherever it is: the oldest files are free.
fn first_line_value<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    content
        .split(js::is_line_terminator)
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':').map(js::trim))
        .filter(|v| !v.is_empty())
}

/// The file is the repository's: it can name anything any number of times.
fn first_files(list: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for file in list.split(", ").filter(|f| !f.is_empty()) {
        if out.len() == MAX_FILES {
            break;
        }
        if !out.iter().any(|f| f == file) {
            out.push(file.to_string());
        }
    }
    out
}

impl Fact {
    pub fn parse(slug: &str, content: &str) -> Fact {
        let (head, body) = content
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .unwrap_or(("", content));
        let of = |key: &str| first_line_value(head, key).map(str::to_string);
        Fact {
            slug: slug.into(),
            name: first_line_value(content, "name").unwrap_or(slug).into(),
            hook: first_line_value(content, "description")
                .unwrap_or_default()
                .into(),
            kind: of("type").unwrap_or_default(),
            outcome: of("outcome"),
            tried_for: of("tried_for"),
            source: of("source"),
            date: of("date"),
            files: first_files(&of("files").unwrap_or_default()),
            body: js::trim(body).into(),
        }
    }

    fn text(&self) -> String {
        format!("{}\n{}\n{}", self.name, self.hook, self.body)
    }

    /// Where it comes from and how old it is, for a reader.
    pub fn origin(&self) -> String {
        let mut parts = Vec::new();
        if let Some(outcome) = &self.outcome {
            let what = match outcome.as_str() {
                "worked" => "tried, it worked",
                "partly" => "tried, it worked partly",
                _ => "tried, it did not work",
            };
            parts.push(match &self.tried_for {
                Some(goal) => format!("{what}, for: {goal}"),
                None => what.to_string(),
            });
        }
        parts.extend(self.date.clone());
        parts.extend(self.source.as_ref().map(|s| format!("source: {s}")));
        parts.join("; ")
    }
}

/// The facts in the order of their file names, or nothing when the project has
/// no memory. A file that cannot be read is left out.
pub fn read(work_dir: &Path) -> Option<Vec<Fact>> {
    let dir = memory_dir(work_dir);
    let mut files = fsx::read_dir_names(&dir).ok()?;
    files.retain(|f| f.ends_with(".md"));
    files.sort_by(|a, b| js::cmp_utf16(a, b));
    Some(
        files
            .iter()
            .filter_map(|f| {
                let content = small_text(&dir.join(f))?;
                Some(Fact::parse(f.strip_suffix(".md")?, &content))
            })
            .collect(),
    )
}

// ---- words ------------------------------------------------------------------

/// A word without its commonest endings, so that "caches" finds "caching".
fn stem(word: &str) -> String {
    let long = |cut: &str, least: usize| {
        word.strip_suffix(cut)
            .filter(|rest| rest.chars().count() >= least)
    };
    let mut out = if let Some(rest) = long("ies", 2) {
        format!("{rest}y")
    } else if let Some(rest) = long("ing", 3).or_else(|| long("ed", 3)) {
        let twice = rest.chars().rev().take(2).collect::<Vec<_>>();
        match twice.as_slice() {
            [a, b] if a == b && !matches!(a, 'l' | 's' | 'z') => {
                rest.strip_suffix(*a).unwrap_or(rest).into()
            }
            _ => rest.to_string(),
        }
    } else if let Some(rest) = long("es", 3) {
        rest.to_string()
    } else if let Some(rest) = long("s", 3).filter(|r| !r.ends_with('s')) {
        rest.to_string()
    } else {
        word.to_string()
    };
    if out.chars().count() > 3 && out.ends_with('e') {
        out.pop();
    }
    out
}

/// `parseHTMLPage` into `parse`, `html`, `page`.
fn humps(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    let mut out = vec![String::new()];
    for (i, c) in chars.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|p| chars.get(p));
        let after = chars.get(i + 1);
        let starts = c.is_uppercase()
            && before.is_some_and(|b| !b.is_uppercase() || after.is_some_and(|a| a.is_lowercase()));
        if starts {
            out.push(String::new());
        }
        if let Some(last) = out.last_mut() {
            last.extend(c.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Words that say nothing about what is asked.
const FILLER: [&str; 34] = [
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "how",
    "in", "is", "it", "of", "on", "or", "that", "the", "this", "to", "was", "we", "what", "when",
    "where", "which", "who", "why", "will", "with",
];

/// The words of a text, each once: parts of names, and the names whole.
fn words(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let all = text.split(|c: char| !c.is_alphanumeric());
    for word in all.filter(|w| !w.is_empty()).take(MAX_WORDS) {
        let parts = humps(word);
        if parts.len() > 1 {
            out.insert(stem(&word.to_lowercase()));
        }
        out.extend(parts.iter().map(|p| stem(p)));
    }
    out
}

struct Words {
    name: HashSet<String>,
    hook: HashSet<String>,
    body: HashSet<String>,
}

impl Words {
    fn of(f: &Fact) -> Words {
        let goal = f.tried_for.as_deref().unwrap_or_default();
        Words {
            name: words(&f.name),
            hook: words(&format!("{} {goal}", f.hook)),
            body: words(&f.body),
        }
    }

    fn weight(&self, word: &str) -> f64 {
        if self.name.contains(word) {
            3.0
        } else if self.hook.contains(word) {
            2.0
        } else if self.body.contains(word) {
            1.0
        } else {
            0.0
        }
    }
}

/// Facts that answer a question, the best first. A rare word counts more than
/// a common one, the name more than the hook, the hook more than the body.
pub fn search<'a>(facts: &'a [Fact], query: &str) -> Vec<&'a Fact> {
    let mut asked = words(query);
    asked.retain(|w| !FILLER.iter().any(|f| stem(f) == *w));
    let indexed: Vec<Words> = facts.iter().map(Words::of).collect();
    let total = facts.len() as f64;
    let rarity: HashMap<&String, f64> = asked
        .iter()
        .map(|w| {
            let having = indexed.iter().filter(|f| f.weight(w) > 0.0).count() as f64;
            (w, (1.0 + (total - having + 0.5) / (having + 0.5)).ln())
        })
        .collect();
    let whole: Vec<String> = query
        .to_lowercase()
        .split(js::is_ws)
        .filter(|t| js::len(t) >= 3)
        .map(str::to_string)
        .collect();
    let mut hits: Vec<(f64, &Fact)> = facts
        .iter()
        .zip(&indexed)
        .map(|(fact, of)| {
            let mut score: f64 = rarity.iter().map(|(w, r)| of.weight(w) * r).sum();
            // A piece of a word still finds it, behind every whole one.
            if score == 0.0 {
                let text = fact.text().to_lowercase();
                let found = whole.iter().filter(|t| text.contains(t.as_str())).count();
                score = found as f64 / 1000.0;
            }
            (score, fact)
        })
        .filter(|(score, _)| *score > 0.0)
        .collect();
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    hits.into_iter().map(|(_, f)| f).collect()
}

// ---- files --------------------------------------------------------------------

/// Names that every second folder has: alone they say nothing.
const COMMON: [&str; 16] = [
    "index",
    "main",
    "mod",
    "lib",
    "readme",
    "package",
    "cargo",
    "__init__",
    "types",
    "utils",
    "config",
    "test",
    "tests",
    "app",
    "makefile",
    "dockerfile",
];

fn compiled(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// What looks like a path or a file name in a text.
fn paths(text: &str) -> Vec<String> {
    static PATH: LazyLock<Option<Regex>> = LazyLock::new(|| {
        compiled(
            r"[A-Za-z0-9_@.\-]*(?:/[A-Za-z0-9_@.\-]+)+/?|[A-Za-z0-9_\-]+(?:\.[A-Za-z0-9_\-]+)*\.[A-Za-z][A-Za-z0-9]{0,9}|[A-Za-z0-9_\-]+/",
        )
    });
    let Some(re) = PATH.as_ref() else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for found in re.find_iter(text) {
        let path = found
            .as_str()
            .trim_start_matches("./")
            .trim_end_matches('.');
        if !path.is_empty() && !out.iter().any(|p| p == path) {
            out.push(path.to_string());
        }
    }
    out
}

fn within(path: &str, end: &str) -> bool {
    path == end
        || path
            .strip_suffix(end)
            .is_some_and(|rest| rest.ends_with('/'))
}

/// Whether a mention means the file at `rel`.
fn means_file(mention: &str, rel: &str) -> bool {
    let bare = !mention.contains('/');
    if bare {
        let stem = mention.split('.').next().unwrap_or_default().to_lowercase();
        if COMMON.contains(&stem.as_str()) && mention != rel {
            return false;
        }
    }
    // A name without an ending would match a word of the text.
    mention.contains('.') && (within(rel, mention) || within(mention, rel))
}

/// Whether a mention means a folder above the file at `rel`.
fn means_folder(mention: &str, rel: &str) -> bool {
    let folder = mention.trim_end_matches('/');
    let named = mention.ends_with('/') || folder.contains('/');
    let last = folder.rsplit('/').next().unwrap_or_default();
    if !named || last.is_empty() || (last.contains('.') && !mention.ends_with('/')) {
        return false;
    }
    let Some((above, _)) = rel.rsplit_once('/') else {
        return false;
    };
    let above = format!("/{above}/");
    above.contains(&format!("/{}/", folder.trim_start_matches('/')))
}

/// The facts that name a file, then, when `folders` is asked for, the ones
/// that name its folder.
pub fn about_file<'a>(facts: &'a [Fact], rel: &str, folders: bool) -> Vec<&'a Fact> {
    let mentions: Vec<Vec<String>> = facts.iter().map(|f| paths(&f.text())).collect();
    let having = |test: &dyn Fn(&str) -> bool| -> Vec<&'a Fact> {
        facts
            .iter()
            .zip(&mentions)
            .filter(|(_, m)| m.iter().any(|p| test(p)))
            .map(|(f, _)| f)
            .collect()
    };
    let mut out = having(&|p| means_file(p, rel));
    if folders {
        for fact in having(&|p| means_folder(p, rel)) {
            if !out.iter().any(|f| f.slug == fact.slug) {
                out.push(fact);
            }
        }
    }
    out
}

/// A path that stays in the project. Fact files come with the repository.
fn inside(path: &str) -> bool {
    !path.starts_with('/') && !path.split('/').any(|p| p == "..")
}

/// The files a fact names that are in the project.
pub fn files_named(work_dir: &Path, texts: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for path in texts.iter().flat_map(|t| paths(t)) {
        if inside(&path) && !out.contains(&path) && work_dir.join(&path).is_file() {
            out.push(path);
        }
        if out.len() == MAX_FILES {
            break;
        }
    }
    out
}

// ---- failures -----------------------------------------------------------------

/// Words that most failures have.
const NOISE: [&str; 43] = [
    "error",
    "errors",
    "failed",
    "failure",
    "failures",
    "test",
    "tests",
    "expected",
    "received",
    "assert",
    "assertion",
    "command",
    "exit",
    "code",
    "line",
    "file",
    "files",
    "cannot",
    "could",
    "found",
    "with",
    "from",
    "that",
    "this",
    "have",
    "does",
    "when",
    "then",
    "than",
    "more",
    "build",
    "npm",
    "cargo",
    "node",
    "python",
    "undefined",
    "null",
    "true",
    "false",
    "warning",
    "stack",
    "trace",
    "running",
];

/// Names of code: more than one part, and long enough to mean one thing.
fn identifiers(text: &str) -> HashSet<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 6 && w.chars().any(char::is_alphabetic))
        .filter(|w| w.trim_matches('_').contains('_') || humps(w).len() > 1)
        .map(str::to_lowercase)
        .collect()
}

/// The facts that say something about a failure: they name a file or an
/// identifier of it, or share two words with it that few facts have.
pub fn about_failure<'a>(facts: &'a [Fact], said: &str) -> Vec<&'a Fact> {
    let said = js::slice_to(said, 20_000);
    let files = paths(&said);
    let names = identifiers(&said);
    let noise: HashSet<String> = NOISE.iter().map(|w| stem(w)).collect();
    let heard: HashSet<String> = words(&said)
        .into_iter()
        .filter(|w| w.chars().count() >= 4 && !noise.contains(w))
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    let indexed: Vec<Words> = facts.iter().map(Words::of).collect();
    let few = (facts.len() / 10).max(2);
    let rare: HashSet<&String> = heard
        .iter()
        .filter(|w| {
            let having = indexed.iter().filter(|f| f.weight(w) > 0.0).count();
            having > 0 && having <= few
        })
        .collect();
    let mut hits: Vec<(usize, &Fact)> = facts
        .iter()
        .zip(&indexed)
        .filter_map(|(fact, of)| {
            let text = fact.text();
            let file = paths(&text).iter().any(|m| {
                files
                    .iter()
                    .any(|f| means_file(m, f.trim_start_matches('/')))
            });
            let name = !identifiers(&text).is_disjoint(&names);
            // The body alone is long enough to share two words with anything.
            let shared = rare.iter().filter(|w| of.weight(w) >= 2.0).count();
            let score = usize::from(file) * 10 + usize::from(name) * 10 + shared;
            (score >= 2).then_some((score, fact))
        })
        .collect();
    hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    hits.into_iter().map(|(_, f)| f).collect()
}

// ---- check again ----------------------------------------------------------------

/// Asks git how many lines changed in a file since a day.
pub type Changed<'a> = &'a dyn Fn(&str, &str) -> Option<u64>;

/// Why a fact has to be checked before it is relied on: a file it named is
/// gone, or at least half as many of its lines changed since as it has now.
pub fn check_again(work_dir: &Path, fact: &Fact, changed: Option<Changed>) -> Option<String> {
    for file in fact.files.iter().filter(|f| inside(f)) {
        let path = work_dir.join(file);
        if !path.exists() {
            return Some(format!("`{file}` is gone"));
        }
        let (Some(changed), Some(date)) = (changed, &fact.date) else {
            continue;
        };
        let Some(lines) = small_text(&path).map(|t| t.lines().count() as u64) else {
            continue;
        };
        if changed(file, date).is_some_and(|n| n > 0 && n * 2 >= lines) {
            return Some(format!("`{file}` has changed a lot since {date}"));
        }
    }
    None
}

/// How long git may take for all the facts of one answer.
pub const GIT_PATIENCE: Duration = Duration::from_secs(3);

/// Asks git under one time limit for all questions together. When it is over
/// the rest is not known.
pub fn git_changes(work_dir: &Path, patience: Duration) -> impl Fn(&str, &str) -> Option<u64> {
    let until = Instant::now() + patience;
    move |file, date| {
        let left = until.saturating_duration_since(Instant::now());
        (!left.is_zero()).then(|| changed_by_git(work_dir, file, date, left))?
    }
}

/// Lines added and removed in a file by the commits since the end of a day.
fn changed_by_git(work_dir: &Path, file: &str, date: &str, patience: Duration) -> Option<u64> {
    static DAY: LazyLock<Option<Regex>> =
        LazyLock::new(|| compiled(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"));
    if !DAY.as_ref()?.is_match(date) {
        return None;
    }
    let since = format!("--since={date}T23:59:59");
    let args = [
        "log",
        since.as_str(),
        "--numstat",
        "--format=",
        "--no-renames",
        "--",
        file,
    ];
    let out = crate::backlog::derive::git_within(work_dir, &args, patience)?;
    let numbers = out.lines().flat_map(|l| l.split('\t').take(2));
    Some(numbers.filter_map(|n| n.parse::<u64>().ok()).sum())
}
