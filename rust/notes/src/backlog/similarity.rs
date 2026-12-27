//! Overlap detection: surface only, never change a sibling.

use std::collections::HashSet;
use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;

use super::{BacklogItem, Status};

pub const RELATED_MIN_SCORE: f64 = 0.5;
/// At or above this a new capture restates a live item and is refused.
pub const NEAR_DUPLICATE_SCORE: f64 = 0.75;
/// Fewer significant words on either title and the score means nothing.
pub const NEAR_DUPLICATE_MIN_TOKENS: usize = 4;
pub const RELATED_MAX: usize = 3;
const PATH_OVERLAP_BONUS: f64 = 0.4;
const IDENTIFIER_OVERLAP_BONUS: f64 = 0.25;
const MIN_SHARED_IDENTIFIERS: usize = 2;

const STOPWORDS: &[&str] = &[
    "add", "and", "are", "back", "but", "can", "check", "drop", "fix", "for", "from", "get", "has",
    "have", "into", "its", "make", "move", "new", "not", "now", "off", "one", "only", "out",
    "over", "set", "should", "so", "some", "still", "stop", "that", "the", "then", "this",
    "update", "use", "using", "was", "when", "where", "which", "why", "with", "would",
];

fn stem(token: &str) -> &str {
    if token.len() > 4 && token.ends_with("es") {
        return &token[..token.len() - 2];
    }
    if token.len() > 3 && token.ends_with('s') {
        return &token[..token.len() - 1];
    }
    token
}

pub(crate) fn significant_tokens(title: &str) -> HashSet<String> {
    let lower = title.to_lowercase();
    let all: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|t| t.len() >= 3)
        .collect();
    let kept: Vec<&str> = all
        .iter()
        .copied()
        .filter(|t| !STOPWORDS.contains(t))
        .collect();
    // A title made of stopwords only would otherwise match nothing.
    let used = if kept.is_empty() { all } else { kept };
    used.into_iter().map(|t| stem(t).to_string()).collect()
}

static ACRONYM: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?-u:\b)[A-Z]{3,}(?-u:\b)").ok());
static STAMP: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)[Vv][0-9]{6,}(?-u:\b)|(?-u:\b)ADR-[0-9]{3,}(?-u:\b)").ok()
});
static SNAKE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?-u:\b)[a-z][a-z0-9]*(?:_[a-z0-9]+)+(?-u:\b)").ok());

fn identifier_tokens(title: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for re in [&ACRONYM, &STAMP] {
        for m in re.iter().flat_map(|re| re.find_iter(title)) {
            out.insert(m.as_str().to_lowercase());
        }
    }
    for m in SNAKE.iter().flat_map(|re| re.find_iter(title)) {
        out.insert(m.as_str().to_string());
    }
    out
}

static PATH_REF: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_/.\-]{2,}\.[A-Za-z]{1,6}(?::[0-9]+)?").ok());

/// File-like words as written, without any `:line`.
pub fn extract_path_refs(text: &str) -> Vec<String> {
    PATH_REF
        .iter()
        .flat_map(|re| re.find_iter(text))
        // The extension is letters only, so a colon can only start a line number.
        .map(|m| m.as_str().split(':').next().unwrap_or_default().to_string())
        .collect()
}

fn file_paths(text: &str) -> HashSet<String> {
    extract_path_refs(text)
        .iter()
        .filter_map(|r| r.rsplit('/').next())
        .filter(|base| !base.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// What the score reads of one item, so a long list is tokenised once.
pub(crate) struct Signature {
    pub tokens: HashSet<String>,
    paths: HashSet<String>,
    identifiers: HashSet<String>,
}

impl Signature {
    pub(crate) fn of(item: &BacklogItem) -> Self {
        Signature {
            tokens: significant_tokens(&item.title),
            paths: file_paths(&format!("{}\n{}", item.title, item.body)),
            identifiers: identifier_tokens(&item.title),
        }
    }

    pub(crate) fn score(&self, other: &Signature) -> f64 {
        if self.tokens.is_empty() || other.tokens.is_empty() {
            return 0.0;
        }
        // Containment, not Jaccard: is the smaller title subsumed by the bigger?
        let containment = self.tokens.intersection(&other.tokens).count() as f64
            / self.tokens.len().min(other.tokens.len()) as f64;
        let paths = if self.paths.intersection(&other.paths).next().is_some() {
            PATH_OVERLAP_BONUS
        } else {
            0.0
        };
        let shared = self.identifiers.intersection(&other.identifiers).count();
        let identifiers = if shared >= MIN_SHARED_IDENTIFIERS {
            IDENTIFIER_OVERLAP_BONUS
        } else {
            0.0
        };
        f64::min(1.0, containment + paths + identifiers)
    }
}

/// How likely two items are the same work, from 0 to 1.
pub fn backlog_similarity(a: &BacklogItem, b: &BacklogItem) -> f64 {
    Signature::of(a).score(&Signature::of(b))
}

pub(crate) fn is_live(status: Status) -> bool {
    !status.is_resolved()
}

/// Live items that look like the same work, best first. For a person to judge.
pub fn related_backlog_items(target: &BacklogItem, others: &[BacklogItem]) -> Vec<BacklogItem> {
    let signature = Signature::of(target);
    let mut scored: Vec<(f64, &BacklogItem)> = others
        .iter()
        .filter(|o| o.id != target.id && is_live(o.status))
        .map(|o| (signature.score(&Signature::of(o)), o))
        .filter(|(score, _)| *score >= RELATED_MIN_SCORE)
        .collect();
    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| js::locale_compare(&a.1.id, &b.1.id))
    });
    scored
        .into_iter()
        .take(RELATED_MAX)
        .map(|(_, item)| item.clone())
        .collect()
}
