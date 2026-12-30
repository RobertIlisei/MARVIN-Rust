//! The read side (`read-graph.ts`): where a graph lies, how big it may be, and
//! what is asked of it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use marvin_base::{fsx, js, paths};
use serde_json::{Value, json};

use crate::doc::{self, Doc, Link, Node};
use crate::graphify::var;

pub const INPROC_DEFAULT_MB: u64 = 240;
const PARSE_MEMO_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Code,
    Knowledge,
}

impl Scope {
    pub fn name(self) -> &'static str {
        match self {
            Scope::Code => "code",
            Scope::Knowledge => "knowledge",
        }
    }
}

pub fn graph_path(work_dir: &str, scope: Scope) -> String {
    let mut path = paths::absolute(Path::new(work_dir));
    path.push("graphify-out");
    if scope == Scope::Knowledge {
        path.push("knowledge");
    }
    path.push("graph.json");
    path.display().to_string()
}

/// `MARVIN_GRAPH_INPROC_MAX_MB`: integer 8..1024, anything else is the default.
pub fn inproc_max_mb(env: &[(String, String)]) -> u64 {
    bounded(
        var(env, "MARVIN_GRAPH_INPROC_MAX_MB"),
        8,
        1024,
        INPROC_DEFAULT_MB,
    )
}

pub(crate) fn bounded(raw: Option<&str>, lo: u64, hi: u64, fallback: u64) -> u64 {
    let s = raw.map(js::trim).unwrap_or_default();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return fallback;
    }
    s.parse::<u64>()
        .ok()
        .filter(|n| (lo..=hi).contains(n))
        .unwrap_or(fallback)
}

/// Size in whole MB when the file is over the limit.
pub fn too_large_mb(env: &[(String, String)], graph_path: &str) -> Option<u64> {
    let bytes = std::fs::metadata(graph_path).ok()?.len();
    (bytes > inproc_max_mb(env) * 1024 * 1024).then(|| bytes.div_ceil(1024 * 1024))
}

pub fn too_large_message(
    env: &[(String, String)],
    graph_path: &str,
    mb: u64,
    hint: Option<&str>,
) -> String {
    format!(
        "graph too large for in-process reads ({mb} MB > {} MB limit, {graph_path}); {}",
        inproc_max_mb(env),
        hint.unwrap_or(
            "use the graphify CLI (graph_query, or `graphify query`/`graphify path`/`graphify explain` in a shell)."
        )
    )
}

struct Parsed {
    path: String,
    stamp: (i64, i64, u64, u64),
    doc: Arc<Doc>,
    generation: u64,
}

/// The last parse, for the burst of calls that wants it: one entry, dropped
/// after a minute.
#[derive(Clone, Default)]
pub struct Memo(Arc<Mutex<(Option<Parsed>, u64)>>);

impl Memo {
    /// The one place a graph file is parsed and kept.
    pub fn read(&self, env: &[(String, String)], graph_path: &str) -> Result<Arc<Doc>, String> {
        if let Some(mb) = too_large_mb(env, graph_path) {
            return Err(too_large_message(env, graph_path, mb, None));
        }
        let stamp = std::fs::metadata(graph_path).ok().map(|m| {
            use std::os::unix::fs::MetadataExt;
            (m.mtime(), m.mtime_nsec(), m.len(), m.ino())
        });
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some(parsed), Some(stamp)) = (&held.0, stamp)
            && parsed.path == graph_path
            && parsed.stamp == stamp
        {
            return Ok(parsed.doc.clone());
        }
        let doc = Arc::new(parse_file(graph_path)?);
        if let Some(stamp) = stamp {
            held.1 += 1;
            let generation = held.1;
            held.0 = Some(Parsed {
                path: graph_path.to_string(),
                stamp,
                doc: doc.clone(),
                generation,
            });
            let memo = Arc::downgrade(&self.0);
            std::thread::spawn(move || {
                std::thread::sleep(PARSE_MEMO_TTL);
                if let Some(memo) = memo.upgrade() {
                    let mut held = memo.lock().unwrap_or_else(|e| e.into_inner());
                    if held.0.as_ref().is_some_and(|p| p.generation == generation) {
                        held.0 = None;
                    }
                }
            });
        }
        Ok(doc)
    }
}

/// Read and parse, keeping nothing.
pub fn parse_file(graph_path: &str) -> Result<Doc, String> {
    let path = Path::new(graph_path);
    let text = fsx::read_text(path).map_err(|e| {
        let syscall = if e.kind() == std::io::ErrorKind::IsADirectory {
            "read"
        } else {
            "open"
        };
        fsx::node_error(&e, syscall, path)
    })?;
    doc::parse(&text)
}

pub fn real_community_name(raw: Option<&str>) -> Option<&str> {
    let trimmed = js::trim(raw?);
    (!trimmed.is_empty() && !is_placeholder(trimmed)).then_some(trimmed)
}

/// `/^community\s+\d+$/i`: what graphify writes when a community was never named.
pub(crate) fn is_placeholder(name: &str) -> bool {
    let Some(rest) = name
        .get(..9)
        .filter(|p| p.eq_ignore_ascii_case("community"))
        .map(|_| &name[9..])
    else {
        return false;
    };
    let digits = rest.trim_start_matches(js::is_ws);
    digits.len() < rest.len() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// A JavaScript number as a key: `NaN` cannot come out of JSON, `-0` is `0`.
fn key(n: f64) -> u64 {
    (n + 0.0).to_bits()
}

/// How often each id is an end of a link, ids in the order first met.
fn degrees(links: &[Link]) -> (HashMap<&str, u64>, Vec<&str>) {
    let mut degree: HashMap<&str, u64> = HashMap::new();
    let mut order = Vec::new();
    for l in links {
        for end in [&l.source, &l.target].into_iter().flatten() {
            let n = degree.entry(end).or_insert(0);
            if *n == 0 {
                order.push(&**end);
            }
            *n += 1;
        }
    }
    (degree, order)
}

fn by_id(nodes: &[Node]) -> HashMap<&str, &Node> {
    nodes
        .iter()
        .filter_map(|n| n.id.as_deref().map(|id| (id, n)))
        .collect()
}

#[derive(Debug, Clone)]
pub struct God {
    pub id: String,
    pub label: String,
    pub degree: u64,
}

#[derive(Debug, Clone)]
pub struct Community {
    pub id: f64,
    pub size: usize,
    pub name: Option<String>,
    pub sample_labels: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub ok: bool,
    pub path: String,
    pub updated_at: Option<String>,
    pub error: Option<String>,
    pub nodes: usize,
    pub edges: usize,
    pub communities_total: usize,
    pub god_nodes: Vec<God>,
    pub communities: Vec<Community>,
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

impl Summary {
    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.ok,
            "path": self.path,
            "exists": self.ok,
            "updatedAt": self.updated_at,
            "error": self.error,
            "stats": {"nodes": self.nodes, "edges": self.edges, "communities": self.communities_total},
            "godNodes": self.god_nodes.iter().map(|g| json!({"id": g.id, "label": g.label, "degree": g.degree})).collect::<Vec<_>>(),
            "communities": self.communities.iter().map(|c| json!({"id": number(c.id), "size": c.size, "name": c.name, "sampleLabels": c.sample_labels})).collect::<Vec<_>>(),
        })
    }
}

pub fn god_nodes(doc: &Doc) -> Result<Vec<God>, String> {
    let (degree, order) = degrees(doc.links()?);
    let nodes = doc.nodes()?;
    // Counts are looked up once, not in every comparison of the sort.
    let mut top: Vec<(u64, &str)> = order.into_iter().map(|id| (degree[id], id)).collect();
    top.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    top.truncate(10);
    Ok(top
        .into_iter()
        .map(|(count, id)| God {
            id: id.to_string(),
            // The last of two nodes with one id, as a `Map` keeps it.
            label: nodes
                .iter()
                .rev()
                .find(|n| n.id.as_deref() == Some(id))
                .and_then(|n| n.label())
                .unwrap_or(id)
                .to_string(),
            degree: count,
        })
        .collect())
}

/// `Err` is what the original throws on a graph it cannot walk.
pub fn summarize(memo: &Memo, env: &[(String, String)], path: &str) -> Result<Summary, String> {
    let empty = |error: String| Summary {
        path: path.to_string(),
        error: Some(error),
        ..Summary::default()
    };
    if !Path::new(path).exists() {
        return Ok(empty(format!("No graph at {path}.")));
    }
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) => return Ok(empty(fsx::node_error(&e, "stat", Path::new(path)))),
    };
    let doc = match memo.read(env, path) {
        Ok(doc) => doc,
        Err(e) => return Ok(empty(e)),
    };
    let god_nodes = god_nodes(&doc)?;
    let nodes = doc.nodes()?;
    let mut index: HashMap<u64, usize> = HashMap::new();
    let mut communities: Vec<Community> = Vec::new();
    for n in nodes {
        let Some(id) = n.community else { continue };
        let at = *index.entry(key(id)).or_insert_with(|| {
            communities.push(Community {
                id,
                size: 0,
                name: None,
                sample_labels: Vec::new(),
            });
            communities.len() - 1
        });
        let c = &mut communities[at];
        c.size += 1;
        if c.sample_labels.len() < 5 {
            c.sample_labels.push(n.name().to_string());
        }
        if c.name.is_none() {
            c.name = real_community_name(n.community_name.as_deref()).map(str::to_string);
        }
    }
    let communities_total = communities.len();
    communities.sort_by_key(|c| std::cmp::Reverse(c.size));
    communities.truncate(20);
    Ok(Summary {
        ok: true,
        path: path.to_string(),
        updated_at: Some(js::iso(fsx::mtime_ms(&meta).trunc() as i64)),
        error: None,
        nodes: nodes.len(),
        edges: doc.links()?.len(),
        communities_total,
        god_nodes,
        communities,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub id: Option<String>,
    pub label: String,
    pub source_file: Option<String>,
    pub line: Option<u32>,
    pub degree: u64,
    pub community: Option<f64>,
}

impl SearchHit {
    /// `src/a.rs:L12`, or nothing for a node without a file.
    pub fn place(&self) -> Option<String> {
        let file = self.source_file.as_deref().filter(|f| !f.is_empty())?;
        Some(match self.line {
            Some(line) => format!("{file}:L{line}"),
            None => file.to_string(),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut out = serde_json::Map::new();
        if let Some(id) = &self.id {
            out.insert("id".into(), id.clone().into());
        }
        out.insert("label".into(), self.label.clone().into());
        out.insert("sourceFile".into(), self.source_file.clone().into());
        out.insert("degree".into(), self.degree.into());
        out.insert(
            "community".into(),
            self.community.map_or(Value::Null, number),
        );
        Value::Object(out)
    }
}

/// `array.slice(0, limit)` for any number.
pub fn slice_len(length: usize, limit: f64) -> usize {
    let n = if limit.is_nan() { 0.0 } else { limit.trunc() };
    if n < 0.0 {
        length.saturating_sub((-n).min(length as f64) as usize)
    } else {
        n.min(length as f64) as usize
    }
}

/// Label search: most query terms matched first, then degree.
pub fn rank(doc: &Doc, query: &str, limit: f64) -> Result<Vec<SearchHit>, String> {
    let (degree, _) = degrees(doc.links()?);
    let q = js::trim(query).to_lowercase();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = HashSet::new();
    let terms: Vec<&str> = q
        .split(js::is_ws)
        .filter(|t| !t.is_empty() && seen.insert(*t))
        .collect();
    let mut hits: Vec<(usize, u64, &Node)> = Vec::new();
    if doc.null_node {
        return Err(crate::doc::null_property("label"));
    }
    for n in doc.nodes()? {
        let label = n.lower_name()?;
        let score = terms.iter().filter(|t| label.contains(**t)).count();
        if score > 0 {
            let d = n.id.as_deref().and_then(|id| degree.get(id)).copied();
            hits.push((score, d.unwrap_or(0), n));
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    hits.truncate(slice_len(hits.len(), limit));
    Ok(hits
        .into_iter()
        .map(|(_, degree, n)| SearchHit {
            id: n.id.as_deref().map(str::to_string),
            label: n.name().to_string(),
            source_file: n.source_file.as_deref().map(str::to_string),
            line: n.line(),
            degree,
            community: n.community,
        })
        .collect())
}

/// The node with this id, or the best label match weighted by degree.
pub fn resolve<'a>(doc: &'a Doc, query: &str) -> Result<Option<(&'a Node, u64)>, String> {
    // A search by id that succeeds before the `null` never reaches it.
    let reached = doc
        .nodes
        .iter()
        .take(doc.nodes_before_null)
        .any(|n| n.id.as_deref() == Some(query));
    let nodes = if doc.null_node && reached {
        &doc.nodes[..]
    } else {
        doc.nodes()?
    };
    let (degree, _) = degrees(doc.links()?);
    let degree_of = |n: &Node| {
        n.id.as_deref()
            .and_then(|id| degree.get(id))
            .copied()
            .unwrap_or(0)
    };
    if let Some(direct) = nodes.iter().find(|n| n.id.as_deref() == Some(query)) {
        return Ok(Some((direct, degree_of(direct))));
    }
    let lower = query.to_lowercase();
    let terms: Vec<&str> = js::trim(&lower)
        .split(js::is_ws)
        .filter(|t| !t.is_empty())
        .collect();
    let mut best: Option<(f64, &Node, u64)> = None;
    for n in nodes {
        let label = n.lower_name()?;
        let score = terms.iter().filter(|t| label.contains(**t)).count();
        if score == 0 {
            continue;
        }
        let d = degree_of(n);
        let effective = (score * 10) as f64 + d as f64 / 100.0;
        if best.is_none_or(|(held, _, _)| effective > held) {
            best = Some((effective, n, d));
        }
    }
    Ok(best.map(|(_, n, d)| (n, d)))
}

/// A graph that cannot be read answers as if it were not there.
pub fn load(memo: &Memo, env: &[(String, String)], path: &str) -> Option<Arc<Doc>> {
    Path::new(path)
        .exists()
        .then(|| memo.read(env, path).ok())
        .flatten()
        .filter(|d| !d.null_root)
}

#[derive(Debug, Clone)]
pub struct Neighbor {
    pub id: String,
    pub label: String,
    pub relation: String,
    pub out: bool,
    pub confidence: String,
    pub source_file: Option<String>,
}

pub fn neighbors<'a>(
    doc: &'a Doc,
    query: &str,
    limit: usize,
) -> Result<Option<(&'a Node, Vec<Neighbor>)>, String> {
    let Some((node, _)) = resolve(doc, query)? else {
        return Ok(None);
    };
    let by_id = by_id(doc.nodes()?);
    let id = node.id.as_deref();
    let mut out = Vec::new();
    for l in doc.links()? {
        let (source, target) = (l.source.as_deref(), l.target.as_deref());
        let found = match (source, target) {
            (s, Some(t)) if s == id && !t.is_empty() => Some((t, true)),
            (Some(s), t) if t == id && !s.is_empty() => Some((s, false)),
            _ => None,
        };
        let Some((other, outward)) = found else {
            continue;
        };
        if out.len() >= limit {
            break;
        }
        let known = by_id.get(other);
        out.push(Neighbor {
            id: other.to_string(),
            label: known.and_then(|n| n.label()).unwrap_or(other).to_string(),
            relation: l.relation.as_deref().unwrap_or("related").to_string(),
            out: outward,
            confidence: l.confidence.as_deref().unwrap_or("EXTRACTED").to_string(),
            source_file: known
                .and_then(|n| n.source_file.as_deref())
                .map(str::to_string),
        });
    }
    Ok(Some((node, out)))
}

#[derive(Debug, Clone)]
pub struct Hop {
    pub id: String,
    pub label: String,
    pub relation: Option<String>,
    pub confidence: Option<String>,
    pub source_file: Option<String>,
}

/// Breadth first over the undirected graph, along the given relations only.
pub fn shortest_path(
    doc: &Doc,
    from: &str,
    to: &str,
    relations: &[String],
) -> Result<Option<Vec<Hop>>, String> {
    let (Some((from, _)), Some((to, _))) = (resolve(doc, from)?, resolve(doc, to)?) else {
        return Ok(None);
    };
    let (from_id, to_id) = (from.id.as_deref(), to.id.as_deref());
    let hop = |id: &str, node: Option<&&Node>, edge: Option<(&str, &str)>| Hop {
        id: id.to_string(),
        label: node.and_then(|n| n.label()).unwrap_or(id).to_string(),
        relation: edge.map(|e| e.0.to_string()),
        confidence: edge.map(|e| e.1.to_string()),
        source_file: node
            .and_then(|n| n.source_file.as_deref())
            .map(str::to_string),
    };
    if from_id == to_id {
        return Ok(Some(vec![hop(from.id_text(), Some(&from), None)]));
    }
    let allowed: HashSet<&str> = relations.iter().map(String::as_str).collect();
    let mut adjacent: HashMap<&str, Vec<(&str, &str, &str)>> = HashMap::new();
    for l in doc.links()? {
        let (Some(source), Some(target)) = (&l.source, &l.target) else {
            continue;
        };
        let relation = l.relation.as_deref().unwrap_or("related");
        if !allowed.is_empty() && !allowed.contains(relation) {
            continue;
        }
        let confidence = l.confidence.as_deref().unwrap_or("EXTRACTED");
        adjacent
            .entry(source)
            .or_default()
            .push((target, relation, confidence));
        adjacent
            .entry(target)
            .or_default()
            .push((source, relation, confidence));
    }
    let by_id = by_id(doc.nodes()?);
    let (Some(from_id), Some(to_id)) = (from_id, to_id) else {
        return Ok(None);
    };
    let mut parent: HashMap<&str, (&str, &str, &str)> = HashMap::new();
    let mut visited: HashSet<&str> = HashSet::from([from_id]);
    let mut queue = VecDeque::from([from_id]);
    while let Some(current) = queue.pop_front() {
        if current == to_id {
            break;
        }
        for (other, relation, confidence) in adjacent.get(current).into_iter().flatten() {
            if visited.insert(other) {
                parent.insert(other, (current, relation, confidence));
                queue.push_back(other);
            }
        }
    }
    if !parent.contains_key(to_id) {
        return Ok(None);
    }
    let mut reversed = vec![hop(to_id, by_id.get(to_id), None)];
    let mut cursor = to_id;
    while cursor != from_id {
        let Some((previous, relation, confidence)) = parent.get(cursor) else {
            break;
        };
        reversed.push(hop(
            previous,
            by_id.get(previous),
            Some((relation, confidence)),
        ));
        cursor = previous;
    }
    reversed.reverse();
    Ok(Some(reversed))
}

/// A call-cache node id to a graph label, tolerating graphify's two id schemes.
type IdLabel = (Arc<str>, Arc<str>);

#[derive(Default)]
pub struct Resolver {
    exact: HashMap<Arc<str>, Arc<str>>,
    by_tail: HashMap<String, Vec<IdLabel>>,
}

fn tail(id: &str) -> &str {
    id.rsplit('_').next().unwrap_or(id)
}

impl Resolver {
    pub fn of(doc: &Doc) -> Resolver {
        let mut out = Resolver::default();
        for n in &doc.nodes {
            let (Some(id), doc::Label::Str(label)) = (&n.id, &n.label) else {
                continue;
            };
            out.exact.insert(id.clone(), label.clone());
            out.by_tail
                .entry(tail(id).to_string())
                .or_default()
                .push((id.clone(), label.clone()));
        }
        out
    }

    pub fn label(&self, nid: &str) -> Option<&str> {
        if let Some(direct) = self.exact.get(nid) {
            return Some(direct);
        }
        let suffix = format!("_{nid}");
        let mut found = None;
        for (id, label) in self.by_tail.get(tail(nid))? {
            if !id.ends_with(&suffix) {
                continue;
            }
            // Two nodes: say nothing rather than guess.
            if found.is_some() {
                return None;
            }
            found = Some(&**label);
        }
        found
    }
}

/// Resolvers held per graph, by the file's modification time.
#[derive(Default)]
pub struct Resolvers(Mutex<HashMap<String, (u64, Arc<Resolver>)>>);

impl Resolvers {
    pub fn get(&self, memo: &Memo, env: &[(String, String)], path: &str) -> Arc<Resolver> {
        let Ok(meta) = std::fs::metadata(path) else {
            return Arc::default();
        };
        let mtime = key(fsx::mtime_ms(&meta));
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, resolver)) = held.get(path)
            && *at == mtime
        {
            return resolver.clone();
        }
        let resolver =
            Arc::new(load(memo, env, path).map_or_else(Resolver::default, |d| Resolver::of(&d)));
        held.insert(path.to_string(), (mtime, resolver.clone()));
        resolver
    }
}
