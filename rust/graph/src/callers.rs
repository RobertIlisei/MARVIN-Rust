//! Who uses a symbol: the graph's calls with file and line, and beside them the
//! lines that only a text search finds. An answer says what was looked at, and
//! never calls a symbol unused because the graph is silent.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::calls::{CallIndex, Site, symbol_of};
use crate::doc::{Doc, Node, line_of};
use crate::path::{basename, relative};
use crate::reach;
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

/// The tests that import or render `names` of `files`, or use code that does.
fn tests_of(s: &Sources, files: &HashSet<&str>, names: Option<&HashSet<String>>) -> reach::Tests {
    let change = reach::Change {
        root: s.text_root,
        text_files: s.files,
        files,
        names,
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
    reach::search(&change, s.files, &[], family, &graphed, |_, _, _| {}).1
}

fn more_tests(left: usize, all: usize) -> String {
    format!("  … {left} more of {all}: raise `limit`")
}

/// The tests of a whole file.
fn tests_of_file(s: &Sources, file: &str, limit: usize) -> String {
    let tests = tests_of(s, &HashSet::from([file]), None);
    if tests.found.is_empty() {
        return format!(
            "No test found that imports, renders or calls something of {file}, directly or one step further. That is no proof: a test can reach it by a name made at run time, or from outside this project."
        );
    }
    let mut out = vec![format!(
        "Tests to run for {file}: {} file(s).",
        tests.found.len()
    )];
    out.extend(tests.render(Size::Rows(limit), more_tests));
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
    let scan = if text::searchable(name) {
        text::search(s.text_root, s.files, &[name], family)
    } else {
        Scan::default()
    };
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
    if q.tests && !found.groups.is_empty() {
        let files: HashSet<&str> = found.groups.iter().map(|g| g.file.as_str()).collect();
        let mut tests = tests_of(s, &files, Some(&HashSet::from([in_graph.to_string()])));
        // What calls it by its name stands below, by function.
        tests
            .found
            .retain(|t| !out.iter().any(|l| l.contains(&t.file)));
        if !tests.found.is_empty() {
            let mut first = vec![format!(
                "Tests that reach '{name}' without calling it by this name: {} file(s).",
                tests.found.len()
            )];
            first.extend(tests.render(Size::Rows(q.limit), more_tests));
            first.append(&mut out);
            out = first;
        }
    }
    out.join("\n")
}

/// The types that implement or extend the nodes in `ids`.
fn implementers(doc: &Doc, root: &str, ids: &HashSet<&str>) -> Vec<Row> {
    let nodes: HashMap<&str, &Node> = doc
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_deref()?, n)))
        .collect();
    let mut out: Vec<Row> = Vec::new();
    for link in &doc.links {
        if !matches!(
            link.relation.as_deref(),
            Some("implements" | "inherits" | "extends")
        ) || link.target.as_deref().is_none_or(|t| !ids.contains(t))
        {
            continue;
        }
        let Some(node) = link.source.as_deref().and_then(|id| nodes.get(id)) else {
            continue;
        };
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
        // With several definitions a line belongs to this one only when the
        // class or module before the name says so.
        let mut undecided = 0;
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
                let before = hits.len();
                hits.retain(|h| h.qualifier.as_deref().is_some_and(|w| group.owned_by(w)));
                undecided += before - hits.len();
            }
            hits
        };
        let (calls, named) = (pick(How::Call), pick(How::Named));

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
        if graphed.rows.is_empty() {
            let who = if self.q.tests {
                "test that calls"
            } else {
                "caller of"
            };
            if calls.is_empty()
                && named.is_empty()
                && abroad.is_empty()
                && undecided == 0
                && self.scan.files > 0
            {
                out.push(format!(
                    "No {who} '{label}' found ({place}): the graph has none, and the text search found no other line that names it."
                ));
                if !self.q.tests {
                    self.elsewhere(&mut out);
                }
                out.push("That does not prove it is unused: a call by reflection or from a generated name, a framework, or code outside this project is not seen.".into());
            } else {
                out.push(format!("The graph has no {who} '{label}' ({place})."));
            }
        } else {
            out.push(format!(
                "{} '{label}' ({place}) — {} function(s) across {} direct call site(s):",
                self.what(),
                graphed.rows.len(),
                graphed.sites
            ));
            let mut rows = graphed.rows;
            // Code before its tests, a caller before a caller's caller.
            rows.sort_by(|a, b| {
                a.test
                    .cmp(&b.test)
                    .then_with(|| marvin_files::collate::compare(&a.file, &b.file))
            });
            rows.extend(self.deeper(&direct, group));
            list(&rows, self.q.limit, false, &mut out);
        }
        let ids = group.nodes.iter().map(|n| n.id_text()).collect();
        let heirs = implementers(self.s.doc, self.s.graph_root, &ids);
        if !heirs.is_empty() {
            out.push(format!("Implemented or extended by {}:", heirs.len()));
            list(&heirs, self.q.limit, false, &mut out);
        }
        self.mentions(&calls, &named, group, &mut out);
        if undecided > 0 {
            out.push(format!(
                "{} more line(s) name a '{}'; {} definitions share the name and nothing on the line says which one is meant.",
                undecided,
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
        let mut out = vec![format!(
            "'{}' has {} definitions. Ask again with one of them as `path/to/File.ext:{}`{} to see only its callers.",
            self.name,
            groups.len(),
            self.name,
            if groups.iter().any(|g| g.class.is_some()) {
                format!(" or `Class.{}`", self.name)
            } else {
                String::new()
            }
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
        for (group, graphed) in found.iter().take(GROUPS_SHOWN) {
            out.push(format!(
                "- {} — {}: {} call site(s) in the graph{}",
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
        let calls = self.left(&used, How::Call);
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
    let rows = implementers(s.doc, s.graph_root, &ids);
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
