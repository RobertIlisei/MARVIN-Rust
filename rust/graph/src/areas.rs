//! A project's areas, read off its own graph (`plan-areas.ts`): MARVIN ships no
//! notion of what a layer is.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use marvin_base::{fsx, js};
use marvin_files::collate;

use crate::read::{self, Memo};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    /// Directory prefix relative to the project's common root.
    pub name: String,
    pub files: usize,
    /// Stemmed tokens distinctive to this area.
    pub vocab: Vec<String>,
    /// Those from directory names: what a project calls its parts.
    pub structural: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Areas {
    pub areas: Vec<Area>,
    pub file_count: usize,
}

const MAX_DEPTH: usize = 3;
const MIN_FILES: usize = 3;
const MIN_SHARE: f64 = 0.05;
const DISTINCT_SHARE: f64 = 0.6;
const LIFT: f64 = 0.2;
const MIN_COUNT: usize = 2;
const MIN_LENGTH: usize = 4;

/// Tooling and tests are folded into their parent.
fn not_a_layer(segment: &str) -> bool {
    segment.starts_with('.')
        || [
            "test",
            "tests",
            "__tests__",
            "spec",
            "specs",
            "e2e",
            "fixture",
            "fixtures",
            "__mocks__",
        ]
        .iter()
        .any(|name| segment.eq_ignore_ascii_case(name))
}

/// A plural is folded onto its singular.
fn stem(mut t: String) -> String {
    if t.len() > 4 && t.ends_with("ies") {
        t.truncate(t.len() - 3);
        t.push('y');
    } else if t.len() > 4 && t.ends_with('s') && !t.ends_with("ss") {
        t.pop();
    }
    t
}

/// Camel-split, lower-case, alphanumeric tokens of at least three characters.
pub fn tokens_of(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut split = Vec::with_capacity(chars.len());
    for (i, c) in chars.iter().enumerate() {
        let previous = i.checked_sub(1).map(|p| chars[p]);
        let camel = c.is_ascii_uppercase()
            && previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit());
        // `HTMLParser`: the last capital starts the next word.
        let acronym = c.is_ascii_uppercase()
            && previous.is_some_and(|p| p.is_ascii_uppercase())
            && chars.get(i + 1).is_some_and(char::is_ascii_lowercase);
        if camel || acronym {
            split.push(' ');
        }
        split.push(*c);
    }
    split
        .split(|c| !c.is_ascii_alphanumeric())
        .map(|raw| stem(raw.iter().collect::<String>().to_ascii_lowercase()))
        .filter(|t| t.len() >= 3 && !t.bytes().all(|b| b.is_ascii_digit()))
        .collect()
}

struct Entry {
    dirs: Vec<String>,
    stem: String,
}

fn collect(memo: &Memo, env: &[(String, String)], graph_path: &str) -> Vec<Entry> {
    let Some(doc) = read::load(memo, env, graph_path) else {
        return Vec::new();
    };
    // The original throws here and its callers take that as no areas.
    if doc.null_node {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for n in &doc.nodes {
        let Some(source) = n.file() else { continue };
        if n.file_type
            .as_deref()
            .is_some_and(|t| !t.is_empty() && t != "code")
        {
            continue;
        }
        let file = source.replace('\\', "/");
        if seen.insert(file.clone()) {
            files.push(file);
        }
    }
    let dirs_of = |f: &str| -> Vec<String> {
        let mut parts: Vec<&str> = f.split('/').collect();
        parts.pop();
        parts
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };
    let Some(first) = files.first() else {
        return Vec::new();
    };
    // The longest common directory: the project root is not an area.
    let mut common = dirs_of(first);
    for f in &files[1..] {
        let dirs = dirs_of(f);
        let shared = common.iter().zip(&dirs).take_while(|(a, b)| a == b).count();
        common.truncate(shared);
        if common.is_empty() {
            break;
        }
    }
    files
        .iter()
        .map(|f| {
            let base = f.rsplit('/').next().unwrap_or(f);
            let stem = match base.rfind('.') {
                Some(i) if i + 1 < base.len() => &base[..i],
                _ => base,
            };
            Entry {
                dirs: dirs_of(f).split_off(common.len()),
                stem: stem.to_string(),
            }
        })
        .collect()
}

type Group<'a> = (String, Vec<&'a Entry>);

fn areas_under<'a>(prefix: &[String], files: &[&'a Entry], depth: usize) -> Vec<Group<'a>> {
    let mut order: HashMap<&str, usize> = HashMap::new();
    let mut groups: Vec<Group<'a>> = Vec::new();
    for f in files {
        let Some(segment) = f.dirs.get(depth).filter(|s| !not_a_layer(s)) else {
            continue;
        };
        let at = *order.entry(segment).or_insert_with(|| {
            groups.push((segment.clone(), Vec::new()));
            groups.len() - 1
        });
        groups[at].1.push(f);
    }
    let min = MIN_FILES.max((files.len() as f64 * MIN_SHARE).ceil() as usize);
    groups.retain(|(_, g)| g.len() >= min);
    groups.sort_by(|a, b| collate::compare(&a.0, &b.0));
    let extended = |segment: &str| {
        let mut name = prefix.to_vec();
        name.push(segment.to_string());
        name
    };
    if groups.len() >= 2 {
        return groups
            .into_iter()
            .flat_map(|(segment, g)| {
                let name = extended(&segment);
                let sub = if name.len() < MAX_DEPTH {
                    areas_under(&name, &g, depth + 1)
                } else {
                    Vec::new()
                };
                if sub.len() >= 2 {
                    sub
                } else {
                    vec![(name.join("/"), g)]
                }
            })
            .collect();
    }
    // One substantial child (`src/`): the split, if any, is below it.
    match groups.first() {
        Some((segment, g)) if prefix.len() + 1 < MAX_DEPTH => {
            areas_under(&extended(segment), g, depth + 1)
        }
        _ => Vec::new(),
    }
}

fn vocabulary(areas: &[Group<'_>]) -> Vec<Area> {
    let mut per_area: Vec<HashMap<String, usize>> = vec![HashMap::new(); areas.len()];
    let mut total: HashMap<String, usize> = HashMap::new();
    let mut directory_tokens: Vec<HashSet<String>> = vec![HashSet::new(); areas.len()];
    for (i, (name, files)) in areas.iter().enumerate() {
        let own = name.split('/').count();
        for f in files {
            let mut seen = HashSet::new();
            for segment in f.dirs.iter().skip(own) {
                for t in tokens_of(segment) {
                    directory_tokens[i].insert(t.clone());
                    seen.insert(t);
                }
            }
            seen.extend(tokens_of(&f.stem));
            for t in seen {
                *per_area[i].entry(t.clone()).or_insert(0) += 1;
                *total.entry(t).or_insert(0) += 1;
            }
        }
    }
    let all_files: usize = areas.iter().map(|a| a.1.len()).sum();
    // A word siblings share names their parent, not either of them.
    let name_tokens = |name: &str| name.split('/').flat_map(tokens_of).collect::<HashSet<_>>();
    let mut owners: HashMap<String, usize> = HashMap::new();
    for (name, _) in areas {
        for t in name_tokens(name) {
            *owners.entry(t).or_insert(0) += 1;
        }
    }
    areas
        .iter()
        .enumerate()
        .map(|(i, (name, files))| {
            let mut vocab = HashSet::new();
            let mut structural = HashSet::new();
            for t in name_tokens(name) {
                if owners.get(&t) == Some(&1) {
                    vocab.insert(t.clone());
                    structural.insert(t);
                }
            }
            let base = files.len() as f64 / all_files.max(1) as f64;
            for (t, n) in &per_area[i] {
                if t.len() < MIN_LENGTH || *n < MIN_COUNT {
                    continue;
                }
                let share = *n as f64 / total.get(t).copied().unwrap_or(*n) as f64;
                if share < DISTINCT_SHARE || share < base + LIFT {
                    continue;
                }
                vocab.insert(t.clone());
                if directory_tokens[i].contains(t) {
                    structural.insert(t.clone());
                }
            }
            let sorted = |set: HashSet<String>| {
                let mut out: Vec<String> = set.into_iter().collect();
                out.sort_by(|a, b| js::cmp_utf16(a, b));
                out
            };
            Area {
                name: name.clone(),
                files: files.len(),
                vocab: sorted(vocab),
                structural: sorted(structural),
            }
        })
        .collect()
}

type Found = (u64, Option<Arc<Areas>>);

#[derive(Default)]
pub struct Cache(Mutex<HashMap<String, Found>>);

/// The areas of the project whose code graph is at `graph_path`; `None` without
/// a graph or with fewer than two. Cached by the graph's modification time.
pub fn discover(
    cache: &Cache,
    memo: &Memo,
    env: &[(String, String)],
    graph_path: &str,
) -> Option<Arc<Areas>> {
    let meta = std::fs::metadata(Path::new(graph_path)).ok()?;
    let mtime = fsx::mtime_ms(&meta).to_bits();
    let mut held = crate::lock(&cache.0);
    if let Some((at, areas)) = held.get(graph_path)
        && *at == mtime
    {
        return areas.clone();
    }
    let files = collect(memo, env, graph_path);
    let all: Vec<&Entry> = files.iter().collect();
    let split = areas_under(&[], &all, 0);
    let areas = (split.len() >= 2).then(|| {
        Arc::new(Areas {
            areas: vocabulary(&split),
            file_count: files.len(),
        })
    });
    held.insert(graph_path.to_string(), (mtime, areas.clone()));
    areas
}

/// The areas a milestone title touches: by a path it names or a word of theirs.
pub fn areas_of_title(areas: &Areas, title: &str, structural: bool) -> Vec<String> {
    let lower = title.to_lowercase();
    let tokens: HashSet<String> = tokens_of(title).into_iter().collect();
    areas
        .areas
        .iter()
        .filter(|a| {
            let words = if structural { &a.structural } else { &a.vocab };
            lower.contains(&a.name.to_lowercase()) || words.iter().any(|t| tokens.contains(t))
        })
        .map(|a| a.name.clone())
        .collect()
}
