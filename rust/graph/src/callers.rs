//! Who uses a symbol: the graph's calls with file and line, and beside them the
//! lines that only a text search finds. An answer says what was looked at, and
//! never calls a symbol unused because the graph is silent.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::calls::{CallIndex, Site, is_constructor, symbol_of};
use crate::doc::{Doc, Link, Node, line_of};
use crate::imports::SCRIPT;
use crate::path::{basename, relative};
use crate::reach::{self, Why};
use crate::read::Resolver;
use crate::rows::Size;
use crate::text::{self, Hit, How, Named, Place, REACH, Scan, is_test_path, lang_of};

/// Definitions whose callers are listed when a name has several.
const GROUPS_WITH_CALLERS: usize = 6;
const GROUPS_SHOWN: usize = 12;
/// Of the lines only the text shows, as many as fit beside the callers: 20 of
/// the usual 30.
fn beside(limit: usize) -> usize {
    (limit * 2 / 3).max(1)
}

const LINES_SHOWN: usize = 12;
const OTHER_FILES: usize = 5;
const FILES_NAMED: usize = 12;
/// Tests named beside the callers, and other types of an interface.
const TESTS_NAMED: usize = 5;
const TYPES_NAMED: usize = 3;
/// The tests of more types that implement one are not looked for.
const HEIRS: usize = 20;

/// What a name asks for: `name`, `Class.name`, `module::name`, `file.rs:name`
/// or the id of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub file: Option<String>,
    /// The class or the module before the name.
    pub owner: Option<String>,
    pub name: String,
}

pub fn asked(symbol: &str) -> Asked {
    let symbol = symbol.trim();
    let symbol = symbol.strip_suffix("()").unwrap_or(symbol).trim();
    let (file, rest) = match symbol.split_once(':') {
        Some((file, rest)) if !file.is_empty() && !rest.is_empty() && !rest.starts_with(':') => {
            (Some(file.to_string()), rest)
        }
        _ => (None, symbol),
    };
    let rest = rest.trim_start_matches('.').replace("::", ".");
    let mut parts = rest.rsplit('.');
    let name = parts.next().unwrap_or_default().to_string();
    Asked {
        file,
        owner: parts.next().filter(|o| !o.is_empty()).map(str::to_string),
        name,
    }
}

/// The definitions in one file and class: overloads are one answer.
#[derive(Debug, Clone)]
pub struct Group<'a> {
    pub nodes: Vec<&'a Node>,
    pub file: String,
    pub class: Option<Arc<str>>,
}

impl Group<'_> {
    fn label(&self) -> String {
        let Some(node) = self.nodes.first() else {
            return String::new();
        };
        match &self.class {
            Some(class) => format!("{class}.{}", node.name().trim_start_matches('.')),
            None => node.name().to_string(),
        }
    }

    fn place(&self) -> String {
        let lines: Vec<String> = self
            .nodes
            .iter()
            .filter_map(|n| n.line())
            .map(|l| format!("L{l}"))
            .collect();
        match lines.as_slice() {
            [] => self.file.clone(),
            _ => format!("{}:{}", self.file, lines.join(",")),
        }
    }

    /// Whether `word` before the name points here: the class, the module, or
    /// the folder of a `mod.rs` / `index.ts`.
    fn owned_by(&self, word: &str) -> bool {
        if self.class.as_deref() == Some(word) {
            return true;
        }
        let mut parts = self.file.rsplit('/');
        let stem = parts.next().unwrap_or_default();
        let stem = stem.split('.').next().unwrap_or_default();
        stem == word
            || (matches!(stem, "mod" | "lib" | "index" | "__init__" | "main")
                && parts.any(|dir| dir.replace('-', "_") == word))
    }
}

pub(crate) fn rel(root: &str, file: &str) -> String {
    if file.starts_with('/') {
        relative(root, file)
    } else {
        file.strip_prefix("./").unwrap_or(file).to_string()
    }
}

/// A definition: code, in a file, and not the file itself. An import of a name
/// from elsewhere is a node too, without a file.
pub(crate) fn is_definition(n: &Node) -> bool {
    n.file().is_some_and(|f| n.name() != basename(f))
        && n.file_type.as_deref().unwrap_or("code") == "code"
}

pub(crate) fn simple_name(n: &Node) -> &str {
    let s = symbol_of(n.name());
    s.rsplit('.').next().unwrap_or(s)
}

fn grouped<'a>(nodes: Vec<&'a Node>, index: &CallIndex, root: &str) -> Vec<Group<'a>> {
    let mut out: Vec<Group<'a>> = Vec::new();
    for node in nodes {
        let file = rel(root, node.file().unwrap_or_default());
        let class = index.class_of.get(node.id_text()).cloned();
        match out.iter_mut().find(|g| g.file == file && g.class == class) {
            Some(group) => group.nodes.push(node),
            None => out.push(Group {
                nodes: vec![node],
                file,
                class,
            }),
        }
    }
    for group in &mut out {
        group.nodes.sort_by_key(|n| n.line());
    }
    // What the project does before what tests it.
    out.sort_by_key(|g| is_test_path(&g.file));
    out
}

/// The definitions meant, and whether the file or class that was named with it
/// matched none of them.
pub struct Resolved<'a> {
    pub groups: Vec<Group<'a>>,
    /// Every definition with this name, also those that were not meant.
    pub all: Vec<Group<'a>>,
    pub owner_unknown: bool,
}

pub fn resolve<'a>(
    doc: &'a Doc,
    index: &CallIndex,
    root: &str,
    asked: &Asked,
    raw: &str,
) -> Resolved<'a> {
    let real: Vec<&Node> = doc.nodes.iter().filter(|n| is_definition(n)).collect();
    if let Some(node) = real.iter().find(|n| n.id.as_deref() == Some(raw.trim())) {
        let name = simple_name(node);
        let all = real
            .iter()
            .filter(|n| simple_name(n) == name)
            .copied()
            .collect();
        return Resolved {
            groups: grouped(vec![node], index, root),
            all: grouped(all, index, root),
            owner_unknown: false,
        };
    }
    let mut named: Vec<&Node> = real
        .iter()
        .filter(|n| simple_name(n) == asked.name)
        .copied()
        .collect();
    if named.is_empty() {
        let lower = asked.name.to_lowercase();
        named = real
            .iter()
            .filter(|n| simple_name(n).to_lowercase() == lower)
            .copied()
            .collect();
    }
    // A constructor with the name of its class: its calls stand under the class.
    let is_maker = |n: &&Node| {
        index
            .class_of
            .get(n.id_text())
            .is_some_and(|c| **c == *simple_name(n))
    };
    if !named.iter().all(is_maker) {
        named.retain(|n| !is_maker(n));
    }
    let all = grouped(named, index, root);
    let mut meant: Vec<Group> = all
        .iter()
        .filter(|g| {
            asked.file.as_deref().is_none_or(|f| {
                let f = f.strip_prefix("./").unwrap_or(f);
                g.file == f
                    || g.file.ends_with(&format!("/{f}"))
                    || basename(&g.file).split('.').next() == Some(f)
            }) && asked.owner.as_deref().is_none_or(|o| g.owned_by(o))
        })
        .cloned()
        .collect();
    let owner_unknown = meant.is_empty() && !all.is_empty();
    if owner_unknown {
        meant = all.clone();
    }
    Resolved {
        groups: meant,
        all,
        owner_unknown,
    }
}

/// One line of an answer: a function and the lines in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub file: String,
    pub lines: Vec<u32>,
    pub hop: i64,
    pub test: bool,
    /// The graph places a call where the name does not stand: the file
    /// changed, or the name is another there.
    pub moved: bool,
    pub via: Option<Arc<str>>,
}

/// The rows of one symbol, and which lines of the text they explain.
#[derive(Debug, Default)]
struct Graphed {
    rows: Vec<Row>,
    sites: usize,
}

struct Reader<'a> {
    root: &'a str,
    resolver: &'a Resolver,
    index: &'a CallIndex,
    nodes: HashMap<&'a str, &'a Node>,
    hits: HashMap<&'a str, Vec<&'a Hit>>,
    /// Files the search read, when it ran.
    searched: bool,
}

impl<'a> Reader<'a> {
    fn caller(&self, id: &str) -> String {
        let label = match self.nodes.get(id) {
            Some(n) => n.name().to_string(),
            None => self.resolver.label(id).unwrap_or(id).to_string(),
        };
        match self.index.class_of.get(id) {
            Some(class) => format!("{class}.{}", label.trim_start_matches('.')),
            None => label,
        }
    }

    /// The line where the name of a call placed at `line` stands.
    fn hit_of(&self, file: &str, line: u32, reach: u32) -> Option<&'a Hit> {
        self.hits
            .get(file)?
            .iter()
            .find(|h| (line..line + reach).contains(&h.line))
            .copied()
    }

    fn rows(&self, sites: &[Site], hop: i64, used: &mut HashSet<(String, u32)>) -> Graphed {
        let mut out = Graphed::default();
        let mut at: HashMap<(String, String), usize> = HashMap::new();
        let mut seen = HashSet::new();
        for site in sites {
            let file = rel(self.root, &site.file);
            let line = line_of(&site.location);
            // The text was searched for the symbol, not for its callers.
            // `Self::new()` makes the class without naming it: the next line
            // that does is another use.
            let reach = if site.via.is_some() { 1 } else { REACH };
            let hit = line
                .filter(|_| hop == 1)
                .and_then(|l| self.hit_of(&file, l, reach));
            if let Some(hit) = hit {
                used.insert((file.clone(), hit.line));
            }
            let shown = hit.map(|h| h.line).or(line);
            if !seen.insert((site.caller.clone(), file.clone(), shown)) {
                continue;
            }
            out.sites += 1;
            let label = self.caller(&site.caller);
            let row = *at.entry((label.clone(), file.clone())).or_insert_with(|| {
                out.rows.push(Row {
                    label,
                    file: file.clone(),
                    lines: Vec::new(),
                    hop,
                    test: is_test_path(&file),
                    moved: false,
                    via: site.via.clone(),
                });
                out.rows.len() - 1
            });
            let row = &mut out.rows[row];
            if let Some(line) = shown.filter(|l| !row.lines.contains(l)) {
                row.lines.push(line);
            }
            row.test |= hit.is_some_and(|h| h.test);
            row.moved |=
                self.searched && hop == 1 && hit.is_none() && line.is_some() && site.via.is_none();
        }
        for row in &mut out.rows {
            row.lines.sort_unstable();
        }
        out
    }
}

/// Rows for lines that only the text search found, named by the function above.
fn mention_rows(doc: &Doc, root: &str, index: &CallIndex, hits: &[&Hit]) -> Vec<Row> {
    let files: HashSet<&str> = hits.iter().map(|h| &*h.file).collect();
    let mut functions: HashMap<String, Vec<(u32, String)>> = HashMap::new();
    for n in &doc.nodes {
        if !n.name().ends_with("()") {
            continue;
        }
        let (Some(file), Some(line)) = (n.file(), n.line()) else {
            continue;
        };
        let file = rel(root, file);
        if files.contains(file.as_str()) {
            let label = match index.class_of.get(n.id_text()) {
                Some(class) => format!("{class}.{}", n.name().trim_start_matches('.')),
                None => n.name().to_string(),
            };
            functions.entry(file).or_default().push((line, label));
        }
    }
    let mut out: Vec<Row> = Vec::new();
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    for hit in hits {
        let near = functions
            .get(&*hit.file)
            .and_then(|all| {
                all.iter()
                    .filter(|(l, _)| *l <= hit.line)
                    .max_by_key(|(l, _)| *l)
            })
            .map_or("", |(_, label)| label);
        let row = *at.entry((&hit.file, near)).or_insert_with(|| {
            out.push(Row {
                label: near.to_string(),
                file: hit.file.to_string(),
                lines: Vec::new(),
                hop: 1,
                test: hit.test,
                moved: false,
                via: None,
            });
            out.len() - 1
        });
        out[row].lines.push(hit.line);
    }
    out
}

fn line_list(lines: &[u32]) -> String {
    let shown: Vec<String> = lines
        .iter()
        .take(LINES_SHOWN)
        .map(|l| format!("L{l}"))
        .collect();
    match lines.len().saturating_sub(LINES_SHOWN) {
        0 => shown.join(","),
        more => format!("{} (+{more} lines)", shown.join(",")),
    }
}

fn row_text(row: &Row, near: bool) -> String {
    let place = if row.lines.is_empty() {
        row.file.clone()
    } else {
        format!("{}:{}", row.file, line_list(&row.lines))
    };
    let mut out = match (near, row.label.is_empty()) {
        (true, true) => format!("  - {place}"),
        (true, false) => format!("  - {place}  (near {})", row.label),
        (false, _) => format!("  - {} — {place}", row.label),
    };
    if row.hop > 1 {
        out.push_str(&format!("  [depth {}]", row.hop));
    }
    if let Some(via) = &row.via {
        out.push_str(&format!("  [through {via}]"));
    }
    if row.moved {
        out.push_str("  [the name is not on this line]");
    }
    out
}

/// `a.rs (3), b.rs`: what a cut list leaves out, by file.
fn by_file<'r>(files: impl Iterator<Item = (&'r str, usize)>) -> String {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (file, n) in files {
        *count.entry(file).or_default() += n;
    }
    let mut all: Vec<(&str, usize)> = count.into_iter().collect();
    all.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let mut out: Vec<String> = all
        .iter()
        .take(FILES_NAMED)
        .map(|(file, n)| {
            if *n > 1 {
                format!("{file} ({n})")
            } else {
                file.to_string()
            }
        })
        .collect();
    if all.len() > FILES_NAMED {
        out.push(format!("{} more file(s)", all.len() - FILES_NAMED));
    }
    out.join(", ")
}

fn list(rows: &[Row], limit: usize, near: bool, out: &mut Vec<String>) {
    out.extend(rows.iter().take(limit).map(|r| row_text(r, near)));
    if rows.len() > limit {
        let left = rows[limit..]
            .iter()
            .map(|r| (r.file.as_str(), r.lines.len().max(1)));
        out.push(format!(
            "  … {} more (raise `limit`), in {}",
            rows.len() - limit,
            by_file(left)
        ));
    }
}

/// What a question is answered from.
pub struct Sources<'a> {
    pub doc: &'a Doc,
    pub index: &'a CallIndex,
    pub resolver: &'a Resolver,
    /// The folder the graph's files are relative to.
    pub graph_root: &'a str,
    /// The checkout whose text is searched: a tab's own, also while its graph
    /// is still the project's.
    pub text_root: &'a str,
    pub files: &'a [String],
}

pub struct Question<'a> {
    pub symbol: &'a str,
    pub depth: i64,
    pub limit: usize,
    /// Only the calls that tests make.
    pub tests: bool,
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Says what the text search read.
fn looked_at(scan: &Scan, family: Option<&str>, named: &Named) -> String {
    let imports = named.hits.iter().filter(|h| h.how == How::Imported).count();
    let mut left_out = Vec::new();
    if imports > 0 {
        left_out.push(count(imports, "import"));
    }
    if named.quiet > 0 {
        left_out.push(format!("{} in comments or strings", named.quiet));
    }
    let left_out = if left_out.is_empty() {
        String::new()
    } else {
        format!("; not listed: {}", left_out.join(", "))
    };
    let skipped = if scan.skipped > 0 {
        format!(" ({} could not be read)", count(scan.skipped, "file"))
    } else {
        String::new()
    };
    format!(
        "Looked at: the graph, and the text of {} {} file(s){skipped}{left_out}.",
        scan.files,
        family.unwrap_or("source"),
    )
}

/// The tests that import or render `names` of `files`, or use code that does,
/// and where `words` stand in the text: one pass for both.
fn tests_of(
    s: &Sources,
    files: &HashSet<&str>,
    names: Option<&HashSet<String>>,
    types: &[reach::Type],
    words: &[&str],
) -> (Scan, reach::Tests) {
    let change = reach::Change {
        root: s.text_root,
        text_files: s.files,
        files,
        names,
        types,
    };
    let graphed = reach::Graphed {
        root: s.graph_root,
        nodes: &s.doc.nodes,
        links: &s.doc.links,
        index: s.index,
    };
    let mut family = files.iter().map(|f| lang_of(f).map(|l| l.family));
    let first = family.next().flatten();
    let family = first.filter(|f| family.all(|other| other == Some(*f)));
    let (scan, mut tests) = reach::search(&change, s.files, words, family, &graphed, |_, _, _| {});
    // A line that only names a word is listed as such, with its function.
    tests.found.retain(|t| !matches!(t.why, Why::Named(_)));
    tests.common.clear();
    (scan, tests)
}

fn more_tests(left: usize, all: usize) -> String {
    format!("  … {left} more of {all}: raise `limit`")
}

/// The tests of a whole file.
fn tests_of_file(s: &Sources, file: &str, limit: usize) -> String {
    let tests = tests_of(s, &HashSet::from([file]), None, &[], &[]).1;
    if tests.found.is_empty() {
        return format!(
            "No test found that imports, renders or calls something of {file}, directly or one step further. That is no proof: a test can reach it through a helper, by a name made at run time, or from outside this project."
        );
    }
    let mut out = vec![format!(
        "Tests to run for {file}: {} file(s).",
        tests.found.len()
    )];
    out.extend(tests.render(Size::Rows(limit), "it", more_tests));
    out.join("\n")
}

pub fn answer(s: &Sources, q: &Question) -> String {
    if q.tests {
        let file = q.symbol.trim();
        let file = file.strip_prefix("./").unwrap_or(file);
        if s.files.iter().any(|f| f == file) {
            return tests_of_file(s, file, q.limit);
        }
    }
    let want = asked(q.symbol);
    let found = resolve(s.doc, s.index, s.graph_root, &want, q.symbol);
    let name = found
        .groups
        .first()
        .and_then(|g| g.nodes.first())
        .map_or(want.name.as_str(), |n| simple_name(n));
    // Two names that differ only in case are one node in the graph.
    let cased = name != want.name
        && name.eq_ignore_ascii_case(&want.name)
        && text::searchable(&want.name)
        && text::search(s.text_root, s.files, &[&want.name], None)
            .names
            .values()
            .any(|n| n.hits.iter().any(|h| h.how == How::Declared));
    let in_graph = name;
    let name = if cased { want.name.as_str() } else { name };
    // `new Thing()` runs the constructor without naming it.
    let name = match found.groups.as_slice() {
        [
            Group {
                class: Some(class),
                file,
                ..
            },
        ] if lang_of(file).is_some_and(|l| l.constructor == name && l.family != "Rust") => class,
        _ => name,
    };
    let family = found
        .groups
        .first()
        .and_then(|g| lang_of(&g.file))
        .map(|l| l.family)
        .filter(|f| {
            found
                .groups
                .iter()
                .all(|g| lang_of(&g.file).is_some_and(|l| l.family == *f))
        });
    let word = text::searchable(name);
    let words = if word { &[name][..] } else { &[] };
    let mut heirs: Vec<(&Node, &Link)> = Vec::new();
    // Of several definitions no tests are named before one is chosen.
    let (scan, tests) = if q.tests || found.groups.len() == 1 {
        let files = found.groups.iter().map(|g| g.file.as_str()).collect();
        let mut names = HashSet::from([in_graph.to_string()]);
        // A test of a script's method imports its class.
        if family == Some(SCRIPT) {
            let classes = found.groups.iter().filter_map(|g| g.class.as_deref());
            names.extend(classes.map(str::to_string));
        }
        let nodes = found.groups.iter().flat_map(|g| &g.nodes);
        heirs = self::heirs(s.doc, &nodes.map(|n| n.id_text()).collect());
        let types = types_of(s.graph_root, &found.groups, &heirs);
        tests_of(s, &files, Some(&names), &types, words)
    } else {
        let scan = text::search(s.text_root, s.files, words, family);
        (scan, reach::Tests::default())
    };
    let scan = if word { scan } else { Scan::default() };
    // Another definition of the name, in another language, may be one that the
    // graph has no node for.
    let foreign = match family {
        Some(family) if scan.files > 0 => {
            let others: Vec<String> = s
                .files
                .iter()
                .filter(|f| lang_of(f).is_some_and(|l| l.family != family))
                .cloned()
                .collect();
            text::search(s.text_root, &others, &[name], None)
        }
        _ => Scan::default(),
    };
    let nothing = Named::default();
    let named = scan.names.get(name).unwrap_or(&nothing);
    let mut reader = Reader {
        root: s.graph_root,
        resolver: s.resolver,
        index: s.index,
        nodes: s
            .doc
            .nodes
            .iter()
            .filter_map(|n| Some((n.id.as_deref()?, n)))
            .collect(),
        hits: HashMap::new(),
        searched: scan.files > 0,
    };
    for hit in &named.hits {
        reader.hits.entry(&hit.file).or_default().push(hit);
    }
    // The definitions are no use of the name.
    let mut used: HashSet<(String, u32)> = HashSet::new();
    for group in &found.all {
        for line in group.nodes.iter().filter_map(|n| n.line()) {
            let line = reader
                .hit_of(&group.file, line, REACH)
                .map_or(line, |h| h.line);
            used.insert((group.file.clone(), line));
        }
    }
    let answer = Answer {
        s,
        q,
        name,
        family,
        scan: &scan,
        named,
        foreign: foreign.names.get(name).unwrap_or(&nothing),
        reader: &reader,
        found: &found,
        above: if q.tests {
            Above::default()
        } else {
            Above::of(s.doc, &found.all)
        },
        tests: &tests,
        heirs: &heirs,
    };
    let mut out = match found.groups.as_slice() {
        [] => answer.unknown(&want),
        [one] => answer.one(one, used),
        many => answer.several(many, used),
    };
    if cased {
        out.insert(
            0,
            format!("The graph has no '{name}' of its own, only '{in_graph}', and may hold both in one node. The text was searched for '{name}'."),
        );
    }
    out.join("\n")
}

/// The nodes that implement or extend those in `ids`, each with its link.
fn heirs<'a>(doc: &'a Doc, ids: &HashSet<&str>) -> Vec<(&'a Node, &'a Link)> {
    let links = doc.links.iter().filter(|link| {
        is_parent_link(link.relation.as_deref())
            && link.target.as_deref().is_some_and(|t| ids.contains(t))
    });
    let links: Vec<&Link> = links.collect();
    // Most symbols have none.
    if links.is_empty() {
        return Vec::new();
    }
    let nodes: HashMap<&str, &Node> = doc
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_deref()?, n)))
        .collect();
    let node = |link: &Link| nodes.get(link.source.as_deref()?).copied();
    let found = links.into_iter().filter_map(|l| Some((node(l)?, l)));
    found.collect()
}

/// The types among what is asked about, and those that stand for them.
fn types_of(root: &str, groups: &[Group], heirs: &[(&Node, &Link)]) -> Vec<reach::Type> {
    let asked = groups.iter().filter(|g| !g.label().ends_with("()"));
    let asked = asked.filter_map(|g| {
        Some(reach::Type {
            file: g.file.clone(),
            name: simple_name(g.nodes.first()?).to_string(),
            heir: false,
        })
    });
    let heirs = if heirs.len() > HEIRS { &[] } else { heirs };
    let heirs = heirs.iter().map(|(node, _)| reach::Type {
        file: rel(root, node.file().unwrap_or_default()),
        name: node.name().to_string(),
        heir: true,
    });
    // One that only a test has is no code that the test uses.
    asked
        .chain(heirs.filter(|t| !is_test_path(&t.file)))
        .collect()
}

/// `heirs`, a row for each.
fn implementers(root: &str, heirs: &[(&Node, &Link)]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for (node, link) in heirs {
        let file = link.source_file.as_deref().filter(|f| !f.is_empty());
        let file = rel(root, file.or(node.file()).unwrap_or_default());
        let row = Row {
            label: node.name().to_string(),
            test: is_test_path(&file),
            file,
            lines: link
                .source_location
                .as_deref()
                .and_then(line_of)
                .into_iter()
                .collect(),
            hop: 1,
            moved: false,
            via: None,
        };
        if !out.contains(&row) {
            out.push(row);
        }
    }
    out.sort_by(|a, b| a.test.cmp(&b.test).then_with(|| a.file.cmp(&b.file)));
    out
}

fn is_parent_link(relation: Option<&str>) -> bool {
    matches!(relation, Some("implements" | "inherits" | "extends"))
}

/// The types above a class, and who owns the members of one name.
#[derive(Default)]
struct Above<'a> {
    owner: HashMap<&'a str, &'a str>,
    parents: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Above<'a> {
    fn of(doc: &'a Doc, all: &[Group<'a>]) -> Above<'a> {
        let mut out = Above::default();
        // What is defined once stands for nothing else.
        if all.len() < 2 {
            return out;
        }
        let members = all.iter().flat_map(|g| &g.nodes);
        let members: HashSet<&str> = members.map(|n| n.id_text()).collect();
        for link in &doc.links {
            let relation = link.relation.as_deref();
            let parent = is_parent_link(relation);
            if !parent && relation != Some("method") {
                continue;
            }
            let (Some(source), Some(target)) = (link.source.as_deref(), link.target.as_deref())
            else {
                continue;
            };
            if parent {
                out.parents.entry(source).or_default().push(target);
            } else if members.contains(target) {
                out.owner.insert(target, source);
            }
        }
        out
    }

    /// The same method in the types above the one of `group`, nearest first,
    /// each with its type.
    fn methods<'g>(&self, group: &Group, all: &'g [Group<'a>]) -> Vec<(&'g Group<'a>, &'a str)> {
        let owner = |n: &&Node| self.owner.get(n.id_text()).copied();
        // Making a child is no call of what makes its parent.
        let makes = |n: &&Node| {
            let class = group.class.as_deref().unwrap_or_default();
            is_constructor(n.name(), class, &group.file)
        };
        if group.nodes.iter().any(makes) {
            return Vec::new();
        }
        let mut open: Vec<&str> = group.nodes.iter().filter_map(owner).collect();
        let own: HashSet<&str> = open.iter().copied().collect();
        let (mut out, mut at) = (Vec::new(), 0);
        while let Some(class) = open.get(at).copied() {
            at += 1;
            for parent in self.parents.get(class).into_iter().flatten() {
                if open.contains(parent) || own.contains(parent) {
                    continue;
                }
                open.push(parent);
                let has = |g: &&Group| g.nodes.iter().any(|n| owner(n) == Some(*parent));
                out.extend(all.iter().filter(has).map(|g| (g, *parent)));
            }
        }
        out
    }
}

/// Tests beside those that call it in the graph.
#[derive(Default)]
struct Further {
    /// They use its file or class, and a call of the name stands in them.
    calling: Vec<reach::Test>,
    rest: reach::Tests,
}

impl Further {
    fn len(&self) -> usize {
        self.calling.len() + self.rest.found.len()
    }
}

/// Calls of the method that another stands for.
#[derive(Default)]
struct Through {
    lines: Vec<String>,
    called: bool,
    /// A test is among them.
    tested: bool,
}

struct Answer<'a, 'b> {
    s: &'b Sources<'a>,
    q: &'b Question<'a>,
    name: &'b str,
    family: Option<&'static str>,
    scan: &'b Scan,
    named: &'b Named,
    /// The name in files of another language than its definition.
    foreign: &'b Named,
    reader: &'b Reader<'b>,
    found: &'b Resolved<'a>,
    above: Above<'a>,
    /// The tests of the one definition that is meant.
    tests: &'b reach::Tests,
    /// The types that implement or extend it.
    heirs: &'b [(&'b Node, &'b Link)],
}

fn sites_of(index: &CallIndex, group: &Group) -> Vec<Site> {
    // Calls from the extraction cache have no ids: all that share the name.
    if index.by_id.is_empty() {
        let name = group.nodes.first().map_or("", |n| simple_name(n));
        return index.by_callee.get(name).cloned().unwrap_or_default();
    }
    let of = |n: &&Node| index.by_id.get(n.id_text()).map_or(&[][..], Vec::as_slice);
    let mut seen: HashSet<&Site> = HashSet::new();
    let sites = group.nodes.iter().flat_map(of);
    sites.filter(|s| seen.insert(s)).cloned().collect()
}

impl Answer<'_, '_> {
    fn what(&self) -> &'static str {
        if self.q.tests {
            "Tests that call"
        } else {
            "Callers of"
        }
    }

    /// Hits that no call of the graph explains.
    fn left(&self, used: &HashSet<(String, u32)>, how: How) -> Vec<&Hit> {
        self.named
            .hits
            .iter()
            .filter(|h| h.how == how && !used.contains(&(h.file.to_string(), h.line)))
            .filter(|h| !self.q.tests || h.test)
            .collect()
    }

    fn rows_of(&self, hits: &[&Hit]) -> Vec<Row> {
        mention_rows(self.s.doc, self.s.graph_root, self.s.index, hits)
    }

    /// Calls of the name in another language: of another thing, or, when the
    /// graph has no node for the one that is meant, of that one.
    fn abroad(&self) -> Vec<&Hit> {
        let calls = self.foreign.hits.iter();
        calls
            .filter(|h| h.how == How::Call && (!self.q.tests || h.test))
            .collect()
    }

    /// The word in pages, configuration and documents: only asked for when
    /// nothing else was found.
    fn elsewhere(&self, out: &mut Vec<String>) {
        if !text::searchable(self.name) {
            return;
        }
        let other = text::other_files(self.s.text_root, self.s.files, self.name);
        if other.is_empty() {
            return;
        }
        let more = if other.len() > OTHER_FILES {
            format!(" and {} more", other.len() - OTHER_FILES)
        } else {
            String::new()
        };
        out.push(format!(
            "The word also stands in files that are not source code: {}{more}.",
            other[..other.len().min(OTHER_FILES)].join(", ")
        ));
    }

    fn unknown(&self, want: &Asked) -> Vec<String> {
        let mut out = vec![format!(
            "'{}' is not defined in the graph.",
            self.q.symbol.trim()
        )];
        // The extraction cache has calls and no symbols.
        if self.s.index.by_id.is_empty()
            && let Some(sites) = self.s.index.by_callee.get(&want.name)
        {
            let graphed = self.reader.rows(sites, 1, &mut HashSet::new());
            out.push(format!(
                "Calls to that name — {} call site(s):",
                graphed.sites
            ));
            list(&graphed.rows, self.q.limit, false, &mut out);
        }
        let calls = self.left(&HashSet::new(), How::Call);
        let named = self.left(&HashSet::new(), How::Named);
        let declared = self.left(&HashSet::new(), How::Declared);
        for (hits, what) in [
            (&declared, "The text search found it declared here:"),
            (&calls, "The text search found it called here:"),
            (&named, "The text search found it named here:"),
        ] {
            if !hits.is_empty() {
                out.push(what.into());
                list(&self.rows_of(hits), beside(self.q.limit), true, &mut out);
            }
        }
        if out.len() == 1 {
            self.elsewhere(&mut out);
            if let Ok(near) = crate::read::rank(self.s.doc, &want.name, 5.0)
                && !near.is_empty()
            {
                let near: Vec<String> = near.into_iter().map(|h| h.label).collect();
                out.push(format!("Similar names in the graph: {}.", near.join(", ")));
            }
        }
        out.push(looked_at(self.scan, None, self.named));
        out
    }

    fn one(&self, group: &Group, mut used: HashSet<(String, u32)>) -> Vec<String> {
        let index = self.s.index;
        let direct = sites_of(index, group);
        let mut graphed = self.reader.rows(&direct, 1, &mut used);
        if self.q.tests {
            graphed.rows.retain(|r| r.test);
            graphed.sites = graphed.rows.iter().map(|r| r.lines.len()).sum();
        }
        let alone = self.found.all.len() == 1;
        let calling: HashSet<&str> = graphed.rows.iter().map(|r| r.file.as_str()).collect();
        let sure = self.sure(&calling);
        // With several definitions a line belongs to this one only when the
        // class or module before the name says so.
        let mut undecided: Vec<&Hit> = Vec::new();
        let mut in_tests: Vec<&Hit> = Vec::new();
        if !alone {
            for other in self
                .found
                .all
                .iter()
                .filter(|g| g.file != group.file || g.class != group.class)
            {
                self.reader.rows(&sites_of(index, other), 1, &mut used);
            }
        }
        let mut pick = |how: How| {
            let mut hits = self.left(&used, how);
            if !alone {
                hits.retain(|h| {
                    let own = h.qualifier.as_deref().is_some_and(|w| group.owned_by(w));
                    if !own && !sure.contains(&*h.file) {
                        undecided.push(h);
                    }
                    if !own && h.test && how == How::Call {
                        in_tests.push(h);
                    }
                    own
                });
            }
            hits
        };
        let (mut calls, mut named) = (pick(How::Call), pick(How::Named));
        in_tests.extend(calls.iter().filter(|h| h.test));
        if !self.told_by_calls(group) {
            in_tests.clear();
        }
        let further = if !self.q.tests {
            Further::default()
        } else if self.told_by_calls(group) {
            self.beside(&calling, &in_tests, &named)
        } else {
            self.beside(&calling, &[], &[calls.as_slice(), &named].concat())
        };
        for hits in [&mut calls, &mut named] {
            hits.retain(|h| !sure.contains(&*h.file));
        }

        let mut out = Vec::new();
        if self.found.owner_unknown {
            out.push(format!(
                "No '{}' under that file or class; this is the only definition the graph has.",
                self.name
            ));
        }
        let abroad = self.abroad();
        let place = group.place();
        let label = group.label();
        let through = self.through(group);
        let mut listed = HashSet::new();
        if self.q.tests && graphed.rows.is_empty() {
            let what = format!("'{label}' ({place})");
            let unsure = calls.iter().chain(&named).chain(&undecided).chain(&abroad);
            out.extend(self.without_callers(&what, further.len(), unsure.copied()));
            out.extend(self.further(&further, &self.meant(group)));
        } else if graphed.rows.is_empty() {
            if calls.is_empty()
                && named.is_empty()
                && abroad.is_empty()
                && undecided.is_empty()
                && !through.called
                && self.scan.files > 0
            {
                out.push(format!(
                    "No caller of '{label}' found ({place}): the graph has none, and the text search found no other line that names it."
                ));
                self.elsewhere(&mut out);
                out.push("That does not prove it is unused: a call by reflection or from a generated name, a framework, or code outside this project is not seen.".into());
            } else {
                let direct = if through.called { "direct " } else { "" };
                out.push(format!(
                    "The graph has no {direct}caller of '{label}' ({place})."
                ));
            }
        } else {
            out.push(format!(
                "{} '{label}' ({place}) — {} function(s) across {} direct call site(s):",
                self.what(),
                graphed.rows.len(),
                graphed.sites
            ));
            let rows = self.in_order(graphed.rows, &direct, group);
            list(&rows, self.q.limit, false, &mut out);
            let shown = rows.into_iter().take(self.q.limit);
            listed.extend(shown.filter(|r| r.test).map(|r| r.file));
            if further.len() > 0 {
                out.push(format!("Further tests to run: {} file(s).", further.len()));
            }
            out.extend(self.further(&further, &self.meant(group)));
        }
        out.extend(through.lines);
        let heirs = implementers(self.s.graph_root, self.heirs);
        if !heirs.is_empty() {
            out.push(format!("Implemented or extended by {}:", heirs.len()));
            list(&heirs, self.q.limit, false, &mut out);
        }
        out.extend(self.passed_over());
        if !self.q.tests {
            let unsure = through.tested || calls.iter().chain(&named).any(|h| h.test);
            self.tests_to_run(group, &listed, unsure, &in_tests, &mut out);
        }
        self.mentions(&calls, &named, group, &mut out);
        if !undecided.is_empty() {
            out.push(format!(
                "{} more line(s) name a '{}'; {} definitions share the name and nothing on the line says which one is meant.",
                undecided.len(),
                self.name,
                self.found.all.len()
            ));
        }
        if !abroad.is_empty() {
            let said = format!(
                "{} line(s) in files of another language call a '{}' too; the graph may have no node for that one:",
                abroad.len(),
                self.name
            );
            if self.found.owner_unknown {
                out.push(said);
                list(&self.rows_of(&abroad), beside(self.q.limit), true, &mut out);
            } else {
                let files = by_file(abroad.iter().map(|h| (&*h.file, 1)));
                out.push(format!("{said} {files}."));
            }
        }
        out.push(if self.scan.files > 0 {
            looked_at(self.scan, self.family, self.named)
        } else {
            "Looked at: the graph only. The text was not searched, so calls the graph has no link for are not shown.".into()
        });
        if self.q.depth > 1 {
            out.push("Callers of callers come from the graph alone.".into());
        }
        out
    }

    /// The files of confirmed tests, when tests are asked for.
    fn sure<'f>(&'f self, calling: &HashSet<&'f str>) -> HashSet<&'f str> {
        if !self.q.tests {
            return HashSet::new();
        }
        let files = self.tests.found.iter().map(|t| t.file.as_str());
        files.chain(calling.iter().copied()).collect()
    }

    /// The confirmed tests other than `listed`: first those that use what is
    /// asked about and have one of the lines in `calls`, with these lines, then
    /// the others, with the lines where the text has the name of a type.
    fn beside(&self, listed: &HashSet<&str>, calls: &[&Hit], types: &[&Hit]) -> Further {
        let tests = self.tests.found.iter();
        let tests = tests.filter(|t| !listed.contains(t.file.as_str()));
        let mut rest: Vec<reach::Test> = tests.cloned().collect();
        let sure: HashSet<&str> = rest.iter().map(|t| t.file.as_str()).collect();
        let here = |hits: &[&Hit]| -> Vec<Row> {
            let hits = hits.iter().filter(|h| sure.contains(&*h.file)).copied();
            let hits: Vec<&Hit> = hits.collect();
            match hits.is_empty() {
                true => Vec::new(),
                false => self.rows_of(&hits),
            }
        };
        let (calls, types) = (here(calls), here(types));
        let calling: HashSet<&str> = calls.iter().map(|r| r.file.as_str()).collect();
        for test in &mut rest {
            // Nothing was changed: one of the definitions stands in it.
            if test.why == Why::Changed {
                test.why = Why::Direct;
            }
            if calling.contains(test.file.as_str()) && test.why == Why::Direct {
                test.lines.clear();
            }
            for row in calls.iter().chain(&types).filter(|r| r.file == test.file) {
                test.lines.extend(&row.lines);
                if !row.label.is_empty() {
                    test.near.push(row.label.clone());
                }
            }
            test.lines.sort_unstable();
            test.lines.dedup();
        }
        rest.sort_by_key(|t| !calling.contains(t.file.as_str()));
        let (calling, found) = rest
            .into_iter()
            .partition(|t| t.why == Why::Direct && calling.contains(t.file.as_str()));
        Further {
            calling,
            rest: reach::Tests {
                found,
                helpers: self.tests.helpers.clone(),
                ..reach::Tests::default()
            },
        }
    }

    /// Whether a call of the name says more than that the test is one of `group`.
    fn told_by_calls(&self, group: &Group) -> bool {
        let function = group.label().ends_with("()");
        function && (self.family != Some(SCRIPT) || group.class.is_some())
    }

    /// `the name 'x'`, and that it alone does not say which one is meant.
    fn shared_name(&self) -> String {
        match self.found.all.len() {
            0 | 1 => format!("the name '{}'", self.name),
            n => format!("the name '{}', which {n} definitions share", self.name),
        }
    }

    /// The rows of `further`; `of` is what these tests use.
    fn further(&self, further: &Further, of: &str) -> Vec<String> {
        let (mut out, size) = (Vec::new(), Size::Rows(self.q.limit));
        if !further.calling.is_empty() {
            let used = of.split(", not always").next().unwrap_or(of);
            out.push(format!(
                "  they use {used} and call {} ({}):",
                self.shared_name(),
                further.calling.len()
            ));
            let rows = further.calling.iter().map(reach::Test::row).collect();
            size.add(&mut out, rows, 0, |left, all| {
                format!("  {}", more_tests(left, all))
            });
        }
        out.extend(further.rest.render(size, of, more_tests));
        out
    }

    /// The first line when no test calls it in the graph.
    fn without_callers<'h>(
        &self,
        what: &str,
        tests: usize,
        unsure: impl Iterator<Item = &'h Hit>,
    ) -> Vec<String> {
        if tests > 0 {
            return vec![format!("Tests to run for {what}: {tests} file(s).")];
        }
        let files: BTreeSet<&str> = unsure.map(|h| &*h.file).collect();
        if !files.is_empty() {
            let files: Vec<String> = files.into_iter().map(str::to_string).collect();
            return vec![format!(
                "No test of {what} is confirmed; the name stands in {} test file(s): {}.",
                files.len(),
                Size::Short.names(&files, TESTS_NAMED)
            )];
        }
        let text = if self.scan.files > 0 {
            "the graph has none, and no test names it in the text"
        } else {
            "the graph has none, and the text was not searched for the name"
        };
        vec![
            format!("No test found for {what}: {text}."),
            "That is no proof: a test can reach it through a helper, by a name made at run time, or from outside this project.".into(),
        ]
    }

    /// Said when the tests of what implements it are missing.
    fn passed_over(&self) -> Option<String> {
        let many = self.heirs.len();
        (many > HEIRS).then(|| {
            format!(
                "The tests of its {many} implementations were not looked for: ask for one of them."
            )
        })
    }

    /// What the tests of `group` are known to use.
    fn meant(&self, group: &Group) -> String {
        let label = group.label();
        let own = !label.ends_with("()")
            && group
                .file
                .rsplit('/')
                .next()
                .is_some_and(|f| f.split('.').next() == Some(&label));
        // Only the imports of a script say which name of a file is meant, and
        // a JVM class is looked for by the name of its file.
        let of = match (self.family, &group.class) {
            (Some(SCRIPT), None) => return "it".into(),
            (Some("JVM"), None) if own => return "it".into(),
            (Some(SCRIPT), Some(_)) => "its class",
            (_, None) => "its file",
            _ => "its file or class",
        };
        format!("{of}, not always '{label}' itself")
    }

    /// Code before its tests, a caller before a caller's caller.
    fn in_order(&self, mut rows: Vec<Row>, direct: &[Site], group: &Group) -> Vec<Row> {
        rows.sort_by(|a, b| {
            a.test
                .cmp(&b.test)
                .then_with(|| marvin_files::collate::compare(&a.file, &b.file))
        });
        rows.extend(self.deeper(direct, group));
        rows
    }

    /// Who calls the same method of an interface or a class above: such a call
    /// may run this one.
    fn through(&self, group: &Group) -> Through {
        let mut out = Through::default();
        // Without ids all that share the name are one.
        if self.s.index.by_id.is_empty() {
            return out;
        }
        let owner = |n: &&Node| self.above.owner.get(n.id_text()).copied();
        let own: HashSet<&str> = group.nodes.iter().filter_map(owner).collect();
        let mut silent = Vec::new();
        for (method, parent) in self.above.methods(group, &self.found.all) {
            let what = format!("'{}' ({})", method.label(), method.place());
            let sites = sites_of(self.s.index, method);
            let graphed = self.reader.rows(&sites, 1, &mut HashSet::new());
            if graphed.rows.is_empty() {
                silent.push(what);
                continue;
            }
            out.called = true;
            out.tested |= graphed.rows.iter().any(|r| r.test);
            let name = method.class.as_deref().unwrap_or_default();
            let ids = HashSet::from([parent]);
            let mut others: Vec<String> = Vec::new();
            for (heir, _) in heirs(self.s.doc, &ids) {
                let mut name = heir.name().to_string();
                // Another type may have the same name elsewhere.
                if Some(name.as_str()) == group.class.as_deref() {
                    let file = rel(self.s.graph_root, heir.file().unwrap_or_default());
                    name = format!("{name} ({file})");
                }
                if !own.contains(heir.id_text()) && !others.contains(&name) {
                    others.push(name);
                }
            }
            others.sort_unstable();
            let others = if others.is_empty() {
                format!("no other type implements or extends {name} in the graph")
            } else {
                format!(
                    "such a call may reach another type that implements or extends {name}: {}",
                    Size::Short.names(&others, TYPES_NAMED)
                )
            };
            out.lines.push(format!(
                "Callers of {what}, which it implements or overrides — {} function(s) across {} direct call site(s); {others}:",
                graphed.rows.len(),
                graphed.sites
            ));
            let rows = self.in_order(graphed.rows, &sites, method);
            list(&rows, self.q.limit, false, &mut out.lines);
        }
        if !out.called && !silent.is_empty() {
            out.lines.push(format!(
                "It implements or overrides {}, which has no caller in the graph.",
                silent.join(" and ")
            ));
        }
        out
    }

    /// The tests to run beside those `listed` as callers.
    fn tests_to_run(
        &self,
        group: &Group,
        listed: &HashSet<String>,
        unsure: bool,
        calls: &[&Hit],
        out: &mut Vec<String>,
    ) {
        let files = listed.iter().map(String::as_str).collect();
        let further = self.beside(&files, calls, &[]);
        let more: Vec<&reach::Test> = further.calling.iter().chain(&further.rest.found).collect();
        let above = format!("the {} test file(s) listed above", listed.len());
        if more.is_empty() {
            out.push(match (listed.is_empty(), unsure) {
                (false, _) if !further.rest.helpers.is_empty() => {
                    format!("Tests to run: {above}, and those that use one of them:")
                }
                (false, _) => format!("Tests to run: {above}; no other found."),
                (true, true) => {
                    "Tests to run: none confirmed; a test named here may reach it.".into()
                }
                (true, false) if !calls.is_empty() => {
                    let files: HashSet<&str> = calls.iter().map(|h| &*h.file).collect();
                    format!(
                        "Tests to run: none confirmed; {} test file(s) call the name '{}': graph_lookup kind 'tests' names them.",
                        files.len(),
                        self.name
                    )
                }
                (true, false) => {
                    "Tests to run: none found. That is no proof: a test can reach it through a helper."
                        .into()
                }
            });
            out.extend(further.rest.through_helpers());
            return;
        }
        let count = if listed.is_empty() {
            format!("{} file(s)", more.len())
        } else {
            format!("{above} and {} more", more.len())
        };
        // Only the imports of a script say which name of a file is meant.
        let of = match (self.family == Some(SCRIPT), &group.class) {
            (true, None) => "import or render it, or use code that does".into(),
            (true, Some(_)) => format!(
                "import its class (not always '{}' itself), or use code that does",
                group.label()
            ),
            _ => format!(
                "use its file or class (not always '{}' itself), or a caller of it",
                group.label()
            ),
        };
        let first = match further.calling.len() {
            0 => String::new(),
            n => format!("; first {n} with a call of {}", self.shared_name()),
        };
        out.push(format!("Tests to run: {count} that {of}{first}:"));
        let rows = more.iter().take(TESTS_NAMED);
        out.extend(rows.map(|t| format!("  {}", t.row().trim_start())));
        if more.len() > TESTS_NAMED {
            out.push(format!(
                "  … {} more: graph_lookup kind 'tests'",
                more.len() - TESTS_NAMED
            ));
        }
        out.extend(further.rest.through_helpers());
    }

    fn mentions(&self, calls: &[&Hit], named: &[&Hit], group: &Group, out: &mut Vec<String>) {
        if !calls.is_empty() {
            out.push(format!(
                "Also mentioned here — {} call line(s) from the text search, not confirmed by the graph:",
                calls.len()
            ));
            list(&self.rows_of(calls), beside(self.q.limit), true, out);
        }
        if named.is_empty() {
            return;
        }
        // A type is named wherever it is used; a function rarely without a call.
        let function = group.nodes.iter().any(|n| n.name().ends_with("()"));
        if function || calls.is_empty() {
            out.push(format!(
                "Named without a call here (passed on, or a type) — {} line(s), not confirmed:",
                named.len()
            ));
            list(&self.rows_of(named), beside(self.q.limit) / 2, true, out);
        } else {
            out.push(format!(
                "Named without a call on {} more line(s): {}.",
                named.len(),
                by_file(named.iter().map(|h| (&*h.file, 1)))
            ));
        }
    }

    /// Who calls the callers, up to the depth asked for.
    fn deeper(&self, direct: &[Site], group: &Group) -> Vec<Row> {
        let mut out: Vec<Row> = Vec::new();
        let mut seen: HashSet<Arc<str>> = group.nodes.iter().filter_map(|n| n.id.clone()).collect();
        let mut frontier: Vec<Arc<str>> = direct.iter().map(|s| s.caller.clone()).collect();
        for hop in 2..=self.q.depth {
            let mut next = Vec::new();
            for id in frontier {
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Some(sites) = self.s.index.by_id.get(&id) else {
                    continue;
                };
                for row in self.reader.rows(sites, hop, &mut HashSet::new()).rows {
                    if !out
                        .iter()
                        .any(|r| r.label == row.label && r.file == row.file)
                    {
                        out.push(row);
                    }
                }
                next.extend(sites.iter().map(|s| s.caller.clone()));
            }
            frontier = next;
        }
        if self.q.tests {
            out.retain(|r| r.test);
        }
        out
    }

    fn several(&self, groups: &[Group], mut used: HashSet<(String, u32)>) -> Vec<String> {
        let again = format!(
            "Ask again with one of them as `path/to/File.ext:{}`{}",
            self.name,
            if groups.iter().any(|g| g.class.is_some()) {
                format!(" or `Class.{}`", self.name)
            } else {
                String::new()
            }
        );
        let mut out = vec![format!(
            "'{}' has {} definitions. {again} to see only its callers and the tests to run.",
            self.name,
            groups.len()
        )];
        if self.found.owner_unknown {
            out.push("None of them is under the file or class that was named.".into());
        }
        let mut found: Vec<(&Group, Graphed)> = groups
            .iter()
            .map(|g| {
                (
                    g,
                    self.reader.rows(&sites_of(self.s.index, g), 1, &mut used),
                )
            })
            .collect();
        if self.q.tests {
            for (_, graphed) in &mut found {
                graphed.rows.retain(|r| r.test);
                graphed.sites = graphed.rows.iter().map(|r| r.lines.len()).sum();
            }
        }
        let listed = groups.len() <= GROUPS_WITH_CALLERS;
        if !listed {
            found.sort_by_key(|(_, graphed)| std::cmp::Reverse(graphed.sites));
        }
        let mut calls = self.left(&used, How::Call);
        if self.q.tests {
            let rows = found.iter().flat_map(|(_, g)| &g.rows);
            let mut calling: HashSet<&str> = rows.map(|r| r.file.as_str()).collect();
            let what = format!("'{}', which has {} definitions", self.name, groups.len());
            let sure = self.sure(&calling);
            if !listed {
                calling.clear();
            }
            let named = groups.iter().any(|g| self.told_by_calls(g));
            let told: &[&Hit] = if named { &calls } else { &[] };
            let further = self.beside(&calling, told, &[]);
            calls.retain(|h| !sure.contains(&*h.file));
            let named = self.left(&used, How::Named);
            let named = named.iter().filter(|h| !sure.contains(&*h.file));
            let unsure = calls.iter().chain(named).copied();
            let mut head = self.without_callers(&what, sure.len(), unsure);
            head.push(format!("{again}."));
            out.splice(0..1, head);
            let of = if self.family == Some(SCRIPT) {
                "one of them"
            } else {
                "the file or class of one of them"
            };
            out.extend(self.further(&further, of));
            out.extend(self.passed_over());
        }
        for (group, graphed) in found.iter().take(GROUPS_SHOWN) {
            let above = self.above.methods(group, &self.found.all);
            let above: Vec<String> = above.iter().map(|(g, _)| g.label()).collect();
            let above = if above.is_empty() {
                String::new()
            } else {
                let names = Size::Short.names(&above, TYPES_NAMED);
                format!("; implements or overrides {names}")
            };
            out.push(format!(
                "- {} — {}: {} call site(s) in the graph{above}{}",
                group.label(),
                group.place(),
                graphed.sites,
                if listed && !graphed.rows.is_empty() {
                    ":"
                } else {
                    ""
                }
            ));
            if listed {
                let mut rows = Vec::new();
                list(
                    &graphed.rows,
                    (self.q.limit / groups.len()).max(3),
                    false,
                    &mut rows,
                );
                out.extend(rows.into_iter().map(|r| format!("  {r}")));
            }
        }
        if groups.len() > GROUPS_SHOWN {
            out.push(format!(
                "- … {} more definitions",
                groups.len() - GROUPS_SHOWN
            ));
        }
        if !calls.is_empty() {
            out.push(format!(
                "Also mentioned here — {} call line(s) from the text search, not confirmed by the graph, and it is open which definition each means:",
                calls.len()
            ));
            if listed {
                list(
                    &self.rows_of(&calls),
                    beside(self.q.limit) / 2,
                    true,
                    &mut out,
                );
            } else {
                out.push(format!(
                    "  {}",
                    by_file(calls.iter().map(|h| (&*h.file, 1)))
                ));
            }
        }
        out.push(looked_at(self.scan, self.family, self.named));
        out
    }
}

/// The words that make a line a type's list of parents.
fn names_a_parent(family: &str, line: &str, name: &str) -> bool {
    let Some(at) = line.find(name) else {
        return false;
    };
    let (before, after) = (&line[..at], &line[at + name.len()..]);
    let word = |text: &str, w: &str| text.split(|c: char| !c.is_alphanumeric()).any(|p| p == w);
    let declares = [
        "class",
        "struct",
        "enum",
        "actor",
        "extension",
        "protocol",
        "interface",
        "object",
        "record",
    ]
    .iter()
    .any(|w| word(before, w));
    match family {
        "Rust" => {
            (word(before, "impl") && !word(before, "for") && word(after, "for"))
                || (word(before, "trait") && before.contains(':'))
        }
        "Swift" | "JVM" | "C#" | "C" if before.contains(':') => declares,
        "Python" => word(before, "class") && before.contains('('),
        _ => word(before, "implements") || word(before, "extends"),
    }
}

/// Who implements or extends a trait, protocol, interface or class.
pub fn implementing(s: &Sources, symbol: &str, limit: usize) -> String {
    let want = asked(symbol);
    let found = resolve(s.doc, s.index, s.graph_root, &want, symbol);
    let name = found
        .groups
        .first()
        .and_then(|g| g.nodes.first())
        .map_or(want.name.as_str(), |n| simple_name(n));
    let mut ids: HashSet<&str> = found
        .groups
        .iter()
        .flat_map(|g| g.nodes.iter().map(|n| n.id_text()))
        .collect();
    // An import of the name from elsewhere stands for it when only one, or
    // none, is defined here.
    if found.all.len() <= 1 {
        let imported = s.doc.nodes.iter().filter(|n| n.file().is_none());
        ids.extend(
            imported
                .filter(|n| simple_name(n) == name)
                .map(|n| n.id_text()),
        );
    }
    let rows = implementers(s.graph_root, &heirs(s.doc, &ids));
    let known: HashSet<(&str, u32)> = rows
        .iter()
        .flat_map(|r| r.lines.iter().map(|l| (r.file.as_str(), *l)))
        .collect();
    let scan = if text::searchable(name) {
        text::search(s.text_root, s.files, &[name], None)
    } else {
        Scan::default()
    };
    let mut beside: Vec<Row> = Vec::new();
    let mut open: Option<(&str, String)> = None;
    let real_root = std::fs::canonicalize(s.text_root).ok();
    for hit in scan.names.get(name).map_or(&[][..], |n| &n.hits) {
        if matches!(hit.how, How::Imported | How::Declared)
            || known.contains(&(&*hit.file, hit.line))
        {
            continue;
        }
        if open.as_ref().is_none_or(|(file, _)| **file != *hit.file) {
            let place = real_root.as_deref().map(|r| text::place(r, &hit.file));
            let text = match place {
                Some(Place::Here(path, _)) => std::fs::read_to_string(path).unwrap_or_default(),
                _ => String::new(),
            };
            open = Some((&hit.file, text));
        }
        let line = open
            .as_ref()
            .and_then(|(_, text)| text.lines().nth(hit.line as usize - 1))
            .unwrap_or_default();
        let family = lang_of(&hit.file).map_or("", |l| l.family);
        if names_a_parent(family, line, name) {
            beside.push(Row {
                label: line.trim().chars().take(100).collect(),
                file: hit.file.to_string(),
                lines: vec![hit.line],
                hop: 1,
                test: hit.test,
                moved: false,
                via: None,
            });
        }
    }
    let defined: Vec<String> = found.groups.iter().map(Group::place).collect();
    let place = if defined.is_empty() {
        "not defined in this project's graph".to_string()
    } else {
        defined.join("; ")
    };
    let mut out = Vec::new();
    if rows.is_empty() {
        out.push(format!(
            "The graph has no type that implements or extends '{name}' ({place})."
        ));
    } else {
        out.push(format!(
            "Implements or extends '{name}' ({place}) — {}:",
            rows.len()
        ));
        list(&rows, limit, false, &mut out);
    }
    if !beside.is_empty() {
        out.push(format!(
            "Also mentioned here — {} line(s) from the text search, not confirmed by the graph:",
            beside.len()
        ));
        list(&beside, self::beside(limit), false, &mut out);
    }
    out.push(if scan.files > 0 {
        format!("Looked at: the graph, and the text of {} source file(s). A list of parents that runs over lines is not seen in the text.", scan.files)
    } else {
        "Looked at: the graph only.".into()
    });
    out.join("\n")
}

/// What depends on a package, and what it depends on.
pub fn depending(doc: &Doc, root: &str, name: &str, limit: usize) -> String {
    let name = name.trim();
    let nodes: HashMap<&str, &Node> = doc
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_deref()?, n)))
        .collect();
    let (mut on, mut of): (Vec<Row>, Vec<Row>) = (Vec::new(), Vec::new());
    let mut known = 0;
    for link in &doc.links {
        if link.relation.as_deref() != Some("depends_on") {
            continue;
        }
        known += 1;
        let end = |id: &Option<Arc<str>>| nodes.get(id.as_deref()?).copied();
        let (Some(source), Some(target)) = (end(&link.source), end(&link.target)) else {
            continue;
        };
        let is = |n: &Node| n.name() == name || n.id_text() == name;
        let row = |n: &Node| Row {
            label: n.name().to_string(),
            file: rel(root, n.file().unwrap_or("outside this project")),
            lines: Vec::new(),
            hop: 1,
            test: false,
            moved: false,
            via: None,
        };
        if is(target) {
            on.push(row(source));
        }
        if is(source) {
            of.push(row(target));
        }
    }
    let mut out = Vec::new();
    if !on.is_empty() {
        out.push(format!("{} package(s) depend on '{name}':", on.len()));
        list(&on, limit, false, &mut out);
    }
    if !of.is_empty() {
        out.push(format!("'{name}' depends on {} package(s):", of.len()));
        list(&of, limit, false, &mut out);
    }
    if out.is_empty() {
        out.push(if known == 0 {
            "The graph has no package dependencies: no manifest it reads was found.".into()
        } else {
            format!("No package named '{name}' among the {known} dependencies in the graph. Ask with the name in the manifest; for a file or module use kind 'importers'.")
        });
    }
    out.push("Looked at: the dependencies the graph read from package manifests.".into());
    out.join("\n")
}
