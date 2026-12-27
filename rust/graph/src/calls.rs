//! A directed call index (`call-index.ts`): from graph.json's `calls` edges, or
//! from the per-file extraction cache of an older graphify.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use marvin_base::{fsx, js, json};
use marvin_files::collate;
use serde_json::Value;

use crate::path::join;
use crate::read::Memo;

/// Above this many call sites one name says nothing.
pub const AMBIGUITY_THRESHOLD: usize = 40;

const ROOT_PLACEHOLDER: &str = "$graphify-root$_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub caller: Arc<str>,
    pub file: Arc<str>,
    pub location: Arc<str>,
}

#[derive(Debug, Clone, Default)]
pub struct CallIndex {
    pub by_callee: HashMap<String, Vec<Site>>,
    pub edges: usize,
    /// Call sites dropped because their source file is gone.
    pub stale: usize,
    pub files: usize,
}

#[derive(Default)]
struct Pool(HashSet<Arc<str>>);

impl Pool {
    fn get(&mut self, s: &str) -> Arc<str> {
        if let Some(held) = self.0.get(s) {
            return held.clone();
        }
        let new: Arc<str> = Arc::from(s);
        self.0.insert(new.clone());
        new
    }
}

#[derive(Default)]
struct Entry {
    work_dir: String,
    ingested: HashSet<String>,
    index: Arc<CallIndex>,
    strings: Pool,
    alive: HashMap<String, bool>,
}

/// One project at a time: the index of a large one is not small.
#[derive(Default)]
pub struct Indexes {
    cache: Mutex<Option<Entry>>,
    graph: Mutex<Option<(String, String, Arc<CallIndex>)>>,
}

/// `"startScheduledTurn()"` → `"startScheduledTurn"`.
pub fn symbol_of(label: &str) -> &str {
    let s = js::trim(label.strip_suffix("()").unwrap_or(label));
    s.strip_prefix('.').unwrap_or(s)
}

fn alive(known: &mut HashMap<String, bool>, path: &str) -> bool {
    if let Some(found) = known.get(path) {
        return *found;
    }
    let found = Path::new(path).exists();
    known.insert(path.to_string(), found);
    found
}

impl Indexes {
    fn graph_calls(
        &self,
        memo: &Memo,
        env: &[(String, String)],
        work_dir: &str,
        graph_file: Option<&str>,
    ) -> Result<Option<Arc<CallIndex>>, String> {
        let file =
            graph_file.map_or_else(|| join(work_dir, "graphify-out/graph.json"), str::to_string);
        let Ok(meta) = fs::metadata(&file) else {
            return Ok(None);
        };
        let stamp = format!("{file}:{}:{}", fsx::mtime_ms(&meta), meta.len());
        let mut held = self.graph.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((dir, at, index)) = held.as_ref()
            && dir == work_dir
            && *at == stamp
        {
            return Ok(Some(index.clone()));
        }
        let Ok(doc) = memo.read(env, &file) else {
            return Ok(None);
        };
        let nodes: HashMap<&str, (&str, &str)> = doc
            .nodes()?
            .iter()
            .filter_map(|n| {
                let id = n.id.as_deref()?;
                Some((
                    id,
                    (
                        n.label().unwrap_or(id),
                        n.source_file.as_deref().unwrap_or_default(),
                    ),
                ))
            })
            .collect();
        let mut index = CallIndex {
            files: 1,
            ..CallIndex::default()
        };
        let mut strings = Pool::default();
        let mut known = HashMap::new();
        if doc.null_link && !doc.from_edges {
            return Err(crate::doc::null_property("relation"));
        }
        let links = if doc.from_edges {
            &[][..]
        } else {
            &doc.links[..]
        };
        for link in links {
            if link.relation.as_deref() != Some("calls") {
                continue;
            }
            let (Some(site), Some(source), Some(target)) = (
                link.source_file.as_deref().filter(|f| !f.is_empty()),
                link.source.as_deref(),
                link.target.as_deref(),
            ) else {
                continue;
            };
            let file_of = |id: &str| nodes.get(id).map(|n| n.1);
            let reversed = file_of(source) != Some(site) && file_of(target) == Some(site);
            let (caller, callee) = if reversed {
                (target, source)
            } else {
                (source, target)
            };
            let Some(callee) = nodes.get(callee) else {
                continue;
            };
            let path = if site.starts_with('/') {
                site.to_string()
            } else {
                join(work_dir, site)
            };
            if !alive(&mut known, &path) {
                index.stale += 1;
                continue;
            }
            let site = Site {
                caller: strings.get(caller),
                file: strings.get(&path),
                location: strings.get(link.source_location.as_deref().unwrap_or_default()),
            };
            index
                .by_callee
                .entry(symbol_of(callee.0).to_string())
                .or_default()
                .push(site);
            index.edges += 1;
        }
        if index.edges == 0 && index.stale == 0 {
            return Ok(None);
        }
        let index = Arc::new(index);
        *held = Some((work_dir.to_string(), stamp, index.clone()));
        Ok(Some(index))
    }

    /// The call index of a project; stale sites are dropped.
    pub fn build(
        &self,
        memo: &Memo,
        env: &[(String, String)],
        work_dir: &str,
        graph_file: Option<&str>,
    ) -> Result<Arc<CallIndex>, String> {
        if let Some(index) = self.graph_calls(memo, env, work_dir, graph_file)? {
            return Ok(index);
        }
        let dir = ast_cache_dir(&join(work_dir, "graphify-out/cache"));
        let Ok(mut names) = fsx::read_dir_names(Path::new(&dir)) else {
            return Ok(Arc::default());
        };
        names.retain(|n| n.ends_with(".json"));
        if names.is_empty() {
            return Ok(Arc::default());
        }
        let mut held = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        // Only new files are read: an entry is never rewritten. One that is
        // gone means the cache was rebuilt.
        let present: HashSet<&str> = names.iter().map(String::as_str).collect();
        let usable = held.as_ref().is_some_and(|e| {
            e.work_dir == work_dir && e.ingested.iter().all(|n| present.contains(n.as_str()))
        });
        if !usable {
            *held = None;
        }
        let entry = held.get_or_insert_with(|| Entry {
            work_dir: work_dir.to_string(),
            ..Entry::default()
        });
        for name in &names {
            if !entry.ingested.insert(name.clone()) {
                continue;
            }
            let Some(parsed) = fsx::read_text(&Path::new(&dir).join(name))
                .ok()
                .and_then(|t| json::parse(&t))
                .filter(|v| !v.is_null())
            else {
                continue;
            };
            let index = Arc::make_mut(&mut entry.index);
            index.files += 1;
            let Some(raw) = parsed.get("raw_calls").and_then(Value::as_array) else {
                continue;
            };
            for call in raw {
                let text = |key: &str| call.get(key).and_then(Value::as_str).unwrap_or_default();
                let callee = text("callee");
                let nid = text("caller_nid");
                let nid = nid.strip_prefix(ROOT_PLACEHOLDER).unwrap_or(nid);
                let raw_file = text("source_file");
                let file = if !raw_file.is_empty() && !raw_file.starts_with('/') {
                    join(work_dir, raw_file)
                } else {
                    raw_file.to_string()
                };
                if callee.is_empty() || nid.is_empty() || file.is_empty() {
                    continue;
                }
                if !alive(&mut entry.alive, &file) {
                    index.stale += 1;
                    continue;
                }
                let site = Site {
                    caller: entry.strings.get(nid),
                    file: entry.strings.get(&file),
                    location: entry.strings.get(text("source_location")),
                };
                index
                    .by_callee
                    .entry(callee.to_string())
                    .or_default()
                    .push(site);
                index.edges += 1;
            }
        }
        Ok(entry.index.clone())
    }
}

/// `localeCompare` with `numeric: true`.
fn numeric_compare(a: &str, b: &str) -> std::cmp::Ordering {
    fn runs(s: &str) -> Vec<&str> {
        let bytes = s.as_bytes();
        let mut out = Vec::new();
        let mut from = 0;
        for at in 1..=bytes.len() {
            if at == bytes.len() || bytes[at].is_ascii_digit() != bytes[from].is_ascii_digit() {
                out.push(&s[from..at]);
                from = at;
            }
        }
        out
    }
    let (x, y) = (runs(a), runs(b));
    for (p, q) in x.iter().zip(&y) {
        let digits = |s: &str| s.bytes().next().is_some_and(|c| c.is_ascii_digit());
        let order = if digits(p) && digits(q) {
            let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
            p.len().cmp(&q.len()).then_with(|| p.cmp(q))
        } else {
            collate::compare(p, q)
        };
        if order.is_ne() {
            return order;
        }
    }
    x.len().cmp(&y.len())
}

/// The newest `cache/ast/<version>/`, else the flat layout.
fn ast_cache_dir(cache: &str) -> String {
    let root = Path::new(cache).join("ast");
    let Ok(entries) = fs::read_dir(&root) else {
        return cache.to_string();
    };
    let mut versions: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    versions.sort();
    versions.sort_by(|a, b| numeric_compare(a, b));
    match versions.pop() {
        Some(newest) => root.join(newest).display().to_string(),
        None => cache.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub nid: Arc<str>,
    pub file: Arc<str>,
    pub lines: Vec<Arc<str>>,
    /// Hops back from the symbol asked for.
    pub depth: i64,
}

#[derive(Debug, Clone)]
pub struct Affected {
    pub symbol: String,
    pub callers: Vec<Caller>,
    pub direct_sites: usize,
    pub ambiguous: bool,
}

/// A caller id to the label it has in the graph.
pub type LabelOf<'f, 'a> = &'f dyn Fn(&str) -> Option<&'a str>;

/// Who calls `symbol`, and who calls them.
pub fn callers_of<'a>(
    index: &CallIndex,
    symbol: &str,
    depth: i64,
    label_of: Option<LabelOf<'_, 'a>>,
) -> Affected {
    let target = symbol_of(symbol);
    let direct = index.by_callee.get(target).map_or(&[][..], Vec::as_slice);
    let ambiguous = direct.len() > AMBIGUITY_THRESHOLD;
    let mut at: HashMap<(Arc<str>, Arc<str>), usize> = HashMap::new();
    let mut found: Vec<Caller> = Vec::new();
    let mut absorb = |sites: &[Site], depth: i64| {
        for s in sites {
            match at.entry((s.caller.clone(), s.file.clone())) {
                std::collections::hash_map::Entry::Occupied(entry) => {
                    let lines = &mut found[*entry.get()].lines;
                    if !s.location.is_empty() && !lines.contains(&s.location) {
                        lines.push(s.location.clone());
                    }
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(found.len());
                    found.push(Caller {
                        nid: s.caller.clone(),
                        file: s.file.clone(),
                        lines: Some(s.location.clone())
                            .filter(|l| !l.is_empty())
                            .into_iter()
                            .collect(),
                        depth,
                    });
                }
            }
        }
    };
    absorb(direct, 1);
    let mut seen = HashSet::new();
    let mut frontier: Vec<&str> = direct
        .iter()
        .map(|s| &*s.caller)
        .filter(|nid| seen.insert(*nid))
        .collect();
    // An ambiguous name is not walked further: it multiplies the noise.
    if let Some(label_of) = label_of.filter(|_| depth > 1 && !ambiguous) {
        for hop in 2..=depth {
            let mut next = Vec::new();
            for nid in frontier {
                let Some(label) = label_of(nid).filter(|l| !l.is_empty()) else {
                    continue;
                };
                let sites = index
                    .by_callee
                    .get(symbol_of(label))
                    .map_or(&[][..], Vec::as_slice);
                if sites.len() > AMBIGUITY_THRESHOLD {
                    continue;
                }
                absorb(sites, hop);
                next.extend(sites.iter().map(|s| &*s.caller).filter(|n| seen.insert(*n)));
            }
            frontier = next;
            if frontier.is_empty() {
                break;
            }
        }
    }
    found.sort_by(|a, b| {
        a.depth
            .cmp(&b.depth)
            .then_with(|| collate::compare(&a.file, &b.file))
    });
    Affected {
        symbol: target.to_string(),
        callers: found,
        direct_sites: direct.len(),
        ambiguous,
    }
}
