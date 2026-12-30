//! The search over names: a message or a few words in, the files and symbols
//! they are about out. Names are split into words, rare words count more, an
//! exact name counts most, tests count less.

use std::collections::{HashMap, HashSet};

use crate::callers::simple_name;
use crate::doc::{Doc, Node};
use crate::path::basename;
use crate::read::SearchHit;
use crate::text::is_test_path;

const STOPWORDS: &str = "the a an and or but of to in on at for with from by as is are was were be \
    been being it its this that these those i you we they he she me my your our their can could \
    should would will shall may might must do does did done have has had not no yes please now then \
    than so if when where which who whom what why how also just only into onto about over under \
    again more most some any all each every both few many much very too here there let lets us \
    make made need needs want wants like new old same other another via per using use used continue \
    proceed go ok okay fix add remove update change check look see run show tell give get set put \
    try still yet one two before after while nobody nothing code file files";

/// Terms of one search: more say no more about it.
const MAX_WORDS: usize = 32;
/// Hits from one file; a name asked for exactly is one more.
const PER_FILE: usize = 2;

/// What the name of a file says about it, against one symbol in it.
const FILE_NAME_WEIGHT: f64 = 3.0;
const EXACT_NAME: f64 = 30.0;
const IN_TESTS: f64 = 0.45;

/// `run`, `runs` and `running` are one word.
fn stem(word: &str) -> String {
    let mut w = word.to_string();
    let mut doubled = false;
    for end in ["ing", "ies", "ied", "es", "ed", "s"] {
        if w.ends_with(end) && w.len() >= end.len() + 3 && !w.ends_with("ss") {
            w.truncate(w.len() - end.len());
            doubled = matches!(end, "ing" | "ed");
            if end.starts_with('i') && end != "ing" {
                w.push('y');
            }
            break;
        }
    }
    let mut last = w.chars().rev();
    if let (Some(a), Some(b)) = (last.next(), last.next())
        && doubled
        && a == b
        && w.len() > 3
        && !matches!(a, 'l' | 's')
    {
        w.pop();
    }
    if w.len() > 4 && w.ends_with('e') {
        w.pop();
    }
    w
}

/// The words in a name: `parseDiffHunk`, `parse_diff_hunk` and
/// `HTTPServer` are split where a reader splits them.
pub fn words_of(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut out = Vec::new();
    let mut from = 0;
    for at in 0..=chars.len() {
        let here = chars.get(at).copied();
        let split = match (at.checked_sub(1).map(|i| chars[i]), here) {
            (_, None) => true,
            (None, _) => false,
            (Some(a), Some(b)) => {
                !b.is_alphanumeric()
                    || !a.is_alphanumeric()
                    || a.is_numeric() != b.is_numeric()
                    || (a.is_lowercase() && b.is_uppercase())
                    || (a.is_uppercase()
                        && b.is_uppercase()
                        && chars.get(at + 1).is_some_and(|c| c.is_lowercase()))
            }
        };
        if split {
            let word: String = chars[from..at].iter().collect();
            if at - from > 1 && word.chars().all(char::is_alphanumeric) {
                out.push(stem(&word.to_lowercase()));
            }
            from = at;
        }
    }
    out
}

fn is_name(word: &str) -> bool {
    let inner = word.trim_matches('_');
    inner.contains('_')
        || inner
            .as_bytes()
            .windows(2)
            .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase())
}

/// What a text asks for.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Asked {
    /// Written as code: in backticks, or as only a name is written.
    pub names: Vec<String>,
    /// The other words, as written, without the ones every message has.
    pub words: Vec<String>,
}

pub fn asked(text: &str) -> Asked {
    let mut out = Asked::default();
    let mut add = |list: fn(&mut Asked) -> &mut Vec<String>, word: &str| {
        let held = list(&mut out);
        if held.len() < MAX_WORDS && !held.iter().any(|w| w == word) {
            held.push(word.to_string());
        }
    };
    for (n, piece) in text.split('`').enumerate() {
        let quoted = n % 2 == 1;
        for token in piece.split_whitespace() {
            // An address and a mention name nothing in the code.
            if !quoted && (token.contains("://") || token.starts_with('@')) {
                continue;
            }
            for word in token.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                let letters = word.chars().filter(|c| c.is_alphabetic()).count();
                if word.chars().count() < 3 || letters == 0 {
                    continue;
                }
                if quoted || is_name(word) {
                    add(|a| &mut a.names, word);
                }
                let lower = word.to_lowercase();
                if !STOPWORDS.split_whitespace().any(|s| s == lower) {
                    add(|a| &mut a.words, word);
                }
            }
        }
    }
    out
}

struct File<'a> {
    nodes: Vec<(&'a Node, HashSet<String>)>,
    /// How strongly each word stands for the file.
    words: HashMap<String, f64>,
}

/// The nodes a text is about, best first, at most two of a file.
pub fn search(doc: &Doc, text: &str, limit: usize) -> Result<Vec<SearchHit>, String> {
    if doc.null_node {
        return Err(crate::doc::null_property("label"));
    }
    let asked = asked(text);
    let mut terms: Vec<String> = Vec::new();
    for word in asked.words.iter().chain(&asked.names) {
        for part in words_of(word) {
            if !terms.contains(&part) {
                terms.push(part);
            }
        }
    }
    let mut degree: HashMap<&str, u64> = HashMap::new();
    for link in doc.links()? {
        for end in [&link.source, &link.target] {
            if let Some(id) = end.as_deref() {
                *degree.entry(id).or_default() += 1;
            }
        }
    }
    let hit = |n: &Node| SearchHit {
        id: n.id.as_deref().map(str::to_string),
        label: n.name().to_string(),
        source_file: n.source_file.as_deref().map(str::to_string),
        line: n.line(),
        degree: degree.get(n.id_text()).copied().unwrap_or(0),
        community: n.community,
    };
    let trimmed = text.trim();
    let mut out: Vec<SearchHit> = Vec::new();
    if let Some(node) = doc.nodes.iter().find(|n| n.id.as_deref() == Some(trimmed)) {
        out.push(hit(node));
    }

    let mut files: HashMap<&str, File> = HashMap::new();
    let mut defined: HashMap<&str, usize> = HashMap::new();
    for n in &doc.nodes {
        let Some(path) = n.file() else { continue };
        // A comment's sentence is no name.
        if matches!(n.file_type.as_deref(), Some("rationale" | "concept")) {
            continue;
        }
        *defined.entry(simple_name(n)).or_default() += 1;
        let words: HashSet<String> = words_of(n.name()).into_iter().collect();
        let file = files.entry(path).or_insert_with(|| File {
            nodes: Vec::new(),
            words: HashMap::new(),
        });
        for word in &words {
            *file.words.entry(word.clone()).or_default() += 1.0;
        }
        file.nodes.push((n, words));
    }
    let mut spread: HashMap<String, f64> = HashMap::new();
    let mut total = 0.0;
    for (path, file) in &mut files {
        let name = basename(path);
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        let dir = &path[..path.len() - name.len()];
        for word in words_of(stem).into_iter().collect::<HashSet<_>>() {
            *file.words.entry(word).or_default() += FILE_NAME_WEIGHT;
        }
        for word in words_of(dir).into_iter().collect::<HashSet<_>>() {
            *file.words.entry(word).or_default() += 1.0;
        }
        for word in file.words.keys() {
            *spread.entry(word.clone()).or_default() += 1.0;
        }
        total += size(file);
    }
    let count = files.len() as f64;
    let average = (total / count).max(1.0);
    let weight: HashMap<&str, f64> = terms
        .iter()
        .filter_map(|t| {
            let in_files = spread.get(t)?;
            Some((
                t.as_str(),
                (1.0 + (count - in_files + 0.5) / (in_files + 0.5)).ln(),
            ))
        })
        .collect();
    let mut scored: Vec<(f64, &str)> = files
        .iter()
        .filter_map(|(path, file)| {
            let share = 1.2 * (0.25 + 0.75 * size(file) / average);
            let mut score: f64 = weight
                .iter()
                .filter_map(|(term, w)| {
                    let times = file.words.get(*term)?;
                    Some(w * times * 2.2 / (times + share))
                })
                .sum();
            // The fewer definitions a name has, the surer it is.
            let exact = file.nodes.iter().filter_map(|(n, _)| {
                let name = simple_name(n);
                asked
                    .names
                    .iter()
                    .any(|a| a == name)
                    .then(|| EXACT_NAME / (1.0 + (defined[name] as f64).ln()))
            });
            score += exact.fold(0.0, f64::max);
            (score > 0.0).then(|| {
                let test = is_test_path(path) || path.split('/').any(|d| d == "examples");
                (rounded(if test { score * IN_TESTS } else { score }), *path)
            })
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));

    for (_, path) in scored {
        if out.len() >= limit {
            break;
        }
        let file = &files[path];
        let mut nodes: Vec<Found> = file
            .nodes
            .iter()
            .map(|(n, words)| {
                let sum: f64 = words.iter().filter_map(|w| weight.get(w.as_str())).sum();
                Found {
                    exact: asked.names.iter().any(|a| a == simple_name(n)),
                    score: rounded(sum / (1.0 + 0.15 * words.len() as f64)),
                    the_file: n.name() == basename(path),
                    degree: degree.get(n.id_text()).copied().unwrap_or(0),
                    node: n,
                    words,
                }
            })
            .collect();
        nodes.sort_by(|a, b| {
            b.exact
                .cmp(&a.exact)
                .then(b.score.total_cmp(&a.score))
                .then(a.the_file.cmp(&b.the_file))
                .then(b.degree.cmp(&a.degree))
        });
        let mut taken = 0;
        let mut said: HashSet<&str> = HashSet::new();
        for Found {
            exact, node, words, ..
        } in nodes
        {
            if out.len() >= limit {
                break;
            }
            let matched: Vec<&str> = words
                .iter()
                .map(String::as_str)
                .filter(|w| weight.contains_key(w))
                .collect();
            // Another hit must say something the ones before it do not.
            let more = matched.iter().any(|w| !said.contains(w));
            if taken > 0 && (!more || (taken >= PER_FILE && !exact)) {
                continue;
            }
            if out.iter().any(|h| h.id.as_deref() == node.id.as_deref()) {
                continue;
            }
            taken += 1;
            said.extend(matched);
            out.push(hit(node));
        }
    }
    Ok(out)
}

/// A node of a file that matched, with what orders it there.
struct Found<'a> {
    exact: bool,
    score: f64,
    the_file: bool,
    degree: u64,
    node: &'a Node,
    words: &'a HashSet<String>,
}

/// The words are added up in any order: the last digits differ from run to run,
/// and two equal files must not change places.
fn rounded(score: f64) -> f64 {
    (score * 1e6).round()
}

/// The words of a file, one that fills it counted as eight.
fn size(file: &File) -> f64 {
    file.words.values().map(|n| n.min(8.0)).sum()
}
