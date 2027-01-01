//! A directed call index: from graph.json's `calls` links, or from the per-file
//! extraction cache of an older graphify.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use marvin_base::{fsx, js, json};
use marvin_files::collate;
use serde_json::Value;

use crate::doc::{Link, Node, Place};
use crate::path::join;
use crate::read::Memo;
use crate::steps;
use crate::text::lang_of;

/// Above this many call sites one name says nothing.
pub const AMBIGUITY_THRESHOLD: usize = 40;

const ROOT_PLACEHOLDER: &str = "$graphify-root$_";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Site {
    pub caller: Arc<str>,
    pub file: Arc<str>,
    pub location: Arc<str>,
    /// graphify chose the callee by its name alone.
    pub inferred: bool,
    /// The constructor through which a class was reached.
    pub via: Option<Arc<str>>,
}

#[derive(Debug, Clone, Default)]
pub struct CallIndex {
    pub by_callee: HashMap<String, Vec<Site>>,
    /// The same by the callee's node id: two symbols with one name stay apart.
    /// Empty when the calls came from the cache, which has names only.
    pub by_id: HashMap<Arc<str>, Vec<Site>>,
    /// A member's id to the name of its class.
    pub class_of: HashMap<Arc<str>, Arc<str>>,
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

/// The member that runs when an object of `class` is made.
pub(crate) fn is_constructor(member: &str, class: &str, file: &str) -> bool {
    let name = symbol_of(member);
    let name = name.rsplit('.').next().unwrap_or(name);
    name == class || lang_of(file).is_some_and(|l| l.constructor == name)
}

fn alive(known: &mut HashMap<String, bool>, path: &str) -> bool {
    if let Some(found) = known.get(path) {
        return *found;
    }
    let found = Path::new(path).exists();
    known.insert(path.to_string(), found);
    found
}

/// Who calls whom over one link, after an older graphify turned some around.
struct Ends<'a> {
    caller: &'a str,
    callee: &'a str,
    file: &'a str,
}

impl<'a> Ends<'a> {
    fn of(link: &'a Link, nodes: &HashMap<&str, &Node>) -> Option<Ends<'a>> {
        let file = link.source_file.as_deref().filter(|f| !f.is_empty())?;
        let (source, target) = (link.source.as_deref()?, link.target.as_deref()?);
        let file_of = |id: &str| {
            nodes
                .get(id)
                .map(|n| n.source_file.as_deref().unwrap_or(""))
        };
        let reversed = file_of(source) != Some(file) && file_of(target) == Some(file);
        let (caller, callee) = if reversed {
            (target, source)
        } else {
            (source, target)
        };
        Some(Ends {
            caller,
            callee,
            file,
        })
    }

    /// Every call the link stands for: its own place, the places where the same
    /// call was seen again, and the call back when the two call each other.
    fn calls(&self, link: &Link, nodes: &HashMap<&str, &Node>) -> Vec<(&'a str, &'a str, Place)> {
        let own = Place {
            source_file: link.source_file.clone(),
            source_location: link.source_location.clone(),
        };
        let mut out = vec![(self.caller, self.callee, own)];
        for place in &link.also_seen {
            let place = Place {
                source_file: place
                    .source_file
                    .clone()
                    .filter(|f| !f.is_empty())
                    .or_else(|| link.source_file.clone()),
                source_location: place.source_location.clone(),
            };
            if !out.iter().any(|(_, _, held)| *held == place) {
                out.push((self.caller, self.callee, place));
            }
        }
        if let Some(back) = &link.reverse_call {
            // Without a place of its own: where the caller is defined.
            let place = match &back.source_file {
                Some(file) if !file.is_empty() => back.clone(),
                _ => nodes
                    .get(self.callee)
                    .map_or_else(Place::default, |n| Place {
                        source_file: n.source_file.clone(),
                        source_location: None,
                    }),
            };
            out.push((self.callee, self.caller, place));
        }
        out
    }
}

impl CallIndex {
    fn add(&mut self, id: Arc<str>, label: &str, site: Site) {
        self.by_callee
            .entry(symbol_of(label).to_string())
            .or_default()
            .push(site.clone());
        self.by_id.entry(id).or_default().push(site);
    }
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
        let _step = steps::time("call-index");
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
        let nodes: HashMap<&str, &Node> = doc
            .nodes()?
            .iter()
            .filter_map(|n| Some((n.id.as_deref()?, n)))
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
        // A constructor's id to its class: `new Thing()` calls both.
        let mut made_by: HashMap<&str, &Node> = HashMap::new();
        for link in links {
            if link.relation.as_deref() != Some("method") {
                continue;
            }
            let end = |id: &Option<Arc<str>>| nodes.get(id.as_deref()?).copied();
            let (Some(class), Some(member)) = (end(&link.source), end(&link.target)) else {
                continue;
            };
            let name = symbol_of(class.name());
            index
                .class_of
                .insert(strings.get(member.id_text()), strings.get(name));
            let file = member.source_file.as_deref().unwrap_or_default();
            if is_constructor(member.name(), name, file) {
                made_by.insert(member.id_text(), class);
            }
        }
        for link in links {
            if link.relation.as_deref() != Some("calls") {
                continue;
            }
            let Some(ends) = Ends::of(link, &nodes) else {
                continue;
            };
            let inferred = link.confidence.as_deref() == Some("INFERRED");
            for (caller, callee, place) in ends.calls(link, &nodes) {
                let Some(callee) = nodes.get(callee) else {
                    continue;
                };
                let site = place.source_file.as_deref().unwrap_or(ends.file);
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
                    location: strings.get(place.source_location.as_deref().unwrap_or_default()),
                    inferred,
                    via: None,
                };
                if let Some(class) = made_by.get(callee.id_text()) {
                    let site = Site {
                        via: Some(strings.get(callee.name())),
                        ..site.clone()
                    };
                    let id = strings.get(class.id_text());
                    // In Java both have one name: counted once under it.
                    if symbol_of(class.name()) == symbol_of(callee.name()) {
                        index.by_id.entry(id).or_default().push(site);
                    } else {
                        index.add(id, class.name(), site);
                    }
                }
                index.add(strings.get(callee.id_text()), callee.name(), site);
                index.edges += 1;
            }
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
                    inferred: false,
                    via: None,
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
