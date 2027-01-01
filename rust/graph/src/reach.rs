//! Which tests a change can break: those that import or render what changed,
//! those that use code that uses it, and, kept apart, those that only name it.
//! From the links of the graph and from the text as it stands now.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use regex::bytes::Regex;

use crate::callers::{is_definition, rel, simple_name};
use crate::calls::CallIndex;
use crate::doc::{Link, Node, line_of};
use crate::imports::{self, Import, Modules, SCRIPT, Taken, folder};
use crate::rows::Size;
use crate::text::{self, How, Lang, Named, Scan, is_test_path, lang_of};

/// A name that stands in more test files than this tells nothing.
const COMMON: usize = 25;
/// Lines given for one file.
const LINES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// The change has it, so it is one of its own tests.
    Changed,
    /// It imports, renders or calls what changed.
    Direct,
    /// It uses this file, which uses what changed.
    Through(String),
    /// The name stands there and nothing shows that it is the same one.
    Named(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    pub file: String,
    pub lines: Vec<u32>,
    pub why: Why,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tests {
    /// By kind, then by file.
    pub found: Vec<Test>,
    /// Names that stand in too many tests to mean anything.
    pub common: Vec<String>,
}

/// What a file that is not a script says about where it belongs.
#[derive(Debug, Clone, Default)]
struct Told {
    /// `import a.b.C`, `from a.b import c`, `use a::b::C`, `#include "x.h"`: its
    /// parts, and where.
    names: Vec<(Vec<String>, u32)>,
    /// The package it is in.
    package: Option<String>,
}

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($text).ok());
    };
}
pattern!(
    JVM_IMPORT,
    r"(?m-u)^[ \t]*import\s+(?:static\s+)?([\w.]+?)(\.\*)?[ \t]*(?:;|\r?$|\s+as\s)"
);
pattern!(JVM_PACKAGE, r"(?m-u)^[ \t]*package\s+([\w.]+)");
pattern!(
    PY_FROM,
    r"(?m-u)^[ \t]*from\s+(\.*)([\w.]*)\s+import\s+(\([^)]*\)|[^\n#]+)"
);
pattern!(PY_IMPORT, r"(?m-u)^[ \t]*import\s+([\w.]+)");
pattern!(
    GO_IMPORT,
    r#"(?m-u)^\s*(?:import\s+)?(?:[\w.]+\s+)?"([\w./-]+)"\s*$"#
);
pattern!(
    RUST_USE,
    r"(?m-u)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?use\s+([^;]+);"
);
pattern!(C_INCLUDE, r#"(?m-u)^[ \t]*#[ \t]*include\s*"([^"\n]+)""#);
pattern!(
    GO_DECLARED,
    r"(?m-u)^(?:func\s+(?:\([^)]*\)\s*)?|type\s+|var\s+|const\s+)([A-Za-z_]\w*)"
);
pattern!(
    RUST_DECLARED,
    r"(?m-u)^pub(?:\([^)]*\))?\s+(?:async\s+|const\s+|unsafe\s+)*(?:fn|struct|enum|trait|const|static|type|union)\s+([A-Za-z_]\w*)"
);

fn all(
    re: &LazyLock<Option<Regex>>,
    text: &[u8],
    mut each: impl FnMut(&regex::bytes::Captures<'_>),
) {
    if let Some(re) = re.as_ref() {
        re.captures_iter(text).for_each(|c| each(&c));
    }
}

fn group(found: &regex::bytes::Captures<'_>, n: usize) -> String {
    found.get(n).map_or(String::new(), |m| {
        String::from_utf8_lossy(m.as_bytes()).into_owned()
    })
}

fn line_at(text: &[u8], at: usize) -> u32 {
    1 + memchr::memchr_iter(b'\n', &text[..at]).count() as u32
}

fn stem(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.split('.').next().unwrap_or(name)
}

fn word_in(text: &[u8], word: &str) -> Option<usize> {
    let ident = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    memchr::memmem::find_iter(text, word).find(|at| {
        !(*at > 0 && ident(&text[at - 1])) && !text.get(at + word.len()).is_some_and(ident)
    })
}

/// A changed file, as the tests of its language name it.
struct Target {
    file: String,
    family: &'static str,
    /// Its path without the ending, in parts; without `__init__`.
    path: Vec<String>,
    package: Option<String>,
    /// Names it declares for others.
    names: Vec<String>,
    /// The folder of a Rust crate, and the name its users write.
    krate: Option<(String, String)>,
}

fn target(root: &std::path::Path, file: &str) -> Option<Target> {
    let lang = lang_of(file)?;
    let text = match text::place(root, file) {
        text::Place::Here(path, meta) if meta.is_file() && meta.len() <= text::MAX_BYTES => {
            std::fs::read(path).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let bare = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let mut path: Vec<String> = bare.split('/').map(str::to_string).collect();
    if path.len() > 1 && path.last().is_some_and(|l| l == "__init__") {
        path.pop();
    }
    let mut package = None;
    let mut names = Vec::new();
    let mut krate = None;
    match lang.family {
        "JVM" => {
            all(&JVM_PACKAGE, &text, |c| {
                package.get_or_insert(group(c, 1));
            });
            names.push(stem(file).to_string());
        }
        "Go" => all(&GO_DECLARED, &text, |c| names.push(group(c, 1))),
        "Rust" => {
            all(&RUST_DECLARED, &text, |c| names.push(group(c, 1)));
            krate = file.rsplit_once("src/").map(|(dir, _)| {
                let dir = dir.trim_end_matches('/');
                let name = std::fs::read_to_string(root.join(dir).join("Cargo.toml"))
                    .ok()
                    .and_then(|toml| {
                        let line = toml.lines().find(|l| l.trim_start().starts_with("name"))?;
                        Some(line.split('"').nth(1)?.replace('-', "_"))
                    });
                let name = name.unwrap_or_else(|| stem(dir).replace('-', "_"));
                (dir.to_string(), name)
            });
        }
        _ => {}
    }
    names.sort_unstable();
    names.dedup();
    Some(Target {
        file: file.into(),
        family: lang.family,
        path,
        package,
        names,
        krate,
    })
}

impl Target {
    fn ends_with(&self, parts: &[String]) -> bool {
        !parts.is_empty() && self.path.ends_with(parts)
    }

    /// Where `text`, a test in `file`, names this file as its language does.
    fn named_by(&self, file: &str, text: &[u8], told: &Told) -> Option<u32> {
        let near = |at: usize| Some(line_at(text, at));
        match self.family {
            "JVM" => {
                for (parts, line) in &told.names {
                    let whole = self.ends_with(parts) && parts.len() > 1;
                    // `import static a.B.c`, `import a.B.Inner`.
                    let part = parts.len() > 2 && self.ends_with(&parts[..parts.len() - 1]);
                    if whole || part {
                        return Some(*line);
                    }
                }
                let package = self.package.as_ref()?;
                let open = told.package.as_ref() == Some(package)
                    || told.names.iter().any(|(parts, _)| {
                        parts.last().is_some_and(|l| l == "*")
                            && parts[..parts.len() - 1].join(".") == *package
                    });
                open.then(|| word_in(text, self.names.first()?))
                    .flatten()
                    .and_then(near)
            }
            "Python" => told
                .names
                .iter()
                .find(|(parts, _)| {
                    // One word is a module beside the test or at the top.
                    let short = parts.len() == 1
                        && self.path.len() > 1
                        && self.path[..self.path.len() - 1].join("/") != folder(file);
                    self.ends_with(parts) && !short
                })
                .map(|(_, line)| *line),
            "Go" => {
                let dir = folder(&self.file);
                let open = folder(file) == dir
                    || told.names.iter().any(|(parts, _)| {
                        let path = parts.join("/");
                        !dir.is_empty() && (path == dir || path.ends_with(&format!("/{dir}")))
                    });
                open.then(|| self.names.iter().find_map(|n| word_in(text, n)))
                    .flatten()
                    .and_then(near)
            }
            "Rust" => {
                let (dir, name) = self.krate.as_ref()?;
                let own = file.starts_with(&format!("{dir}/")) || dir.is_empty();
                let module = self.path.last()?;
                told.names
                    .iter()
                    .find(|(parts, _)| {
                        let first = parts.first().map(String::as_str).unwrap_or_default();
                        (first == name.as_str() || (own && matches!(first, "crate" | "super")))
                            && (parts.iter().skip(1).any(|p| p == module)
                                || parts.iter().any(|p| self.names.binary_search(p).is_ok()))
                    })
                    .map(|(_, line)| *line)
            }
            "C" => told
                .names
                .iter()
                .find(|(parts, _)| self.ends_with(parts))
                .map(|(_, line)| *line),
            _ => None,
        }
    }
}

fn dotted(name: &str) -> Vec<String> {
    name.split('.')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

fn told(file: &str, text: &[u8], lang: &Lang) -> Told {
    let mut out = Told::default();
    let at = |c: &regex::bytes::Captures<'_>| {
        let whole = c.get(0).map_or(0..0, |m| m.range());
        let blank = text[whole.clone()].len() - text[whole.clone()].trim_ascii_start().len();
        line_at(text, whole.start + blank)
    };
    match lang.family {
        "JVM" => {
            all(&JVM_PACKAGE, text, |c| {
                out.package.get_or_insert(group(c, 1));
            });
            all(&JVM_IMPORT, text, |c| {
                let mut parts = dotted(&group(c, 1));
                if c.get(2).is_some() {
                    parts.push("*".into());
                }
                out.names.push((parts, at(c)));
            });
        }
        "Python" => {
            all(&PY_FROM, text, |c| {
                let (dots, module) = (group(c, 1).len(), group(c, 2));
                let mut parts = Vec::new();
                if dots > 0 {
                    parts = folder(file).split('/').map(str::to_string).collect();
                    parts.truncate(parts.len().saturating_sub(dots - 1));
                }
                parts.extend(dotted(&module));
                let list = group(c, 3);
                for name in list.trim_matches(['(', ')']).split(',') {
                    let Some(name) = name.split_whitespace().next() else {
                        continue;
                    };
                    let mut whole = parts.clone();
                    whole.push(name.to_string());
                    out.names.push((whole, at(c)));
                }
                out.names.push((parts, at(c)));
            });
            all(&PY_IMPORT, text, |c| {
                out.names.push((dotted(&group(c, 1)), at(c)));
            });
        }
        "Go" => all(&GO_IMPORT, text, |c| {
            let parts = group(c, 1).split('/').map(str::to_string).collect();
            out.names.push((parts, at(c)));
        }),
        "Rust" => all(&RUST_USE, text, |c| {
            let parts = group(c, 1)
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect();
            out.names.push((parts, at(c)));
        }),
        "C" => all(&C_INCLUDE, text, |c| {
            let name = group(c, 1);
            let bare = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
            let parts = bare.split('/').filter(|p| !matches!(*p, "." | ".."));
            out.names.push((parts.map(str::to_string).collect(), at(c)));
        }),
        _ => {}
    }
    out
}

/// What is asked about: whole files, or some names of one file.
pub struct Change<'a> {
    pub root: &'a str,
    pub text_files: &'a [String],
    pub files: &'a HashSet<&'a str>,
    /// `None`: everything the files hold.
    pub names: Option<&'a HashSet<String>>,
}

/// A test file and the lines in it.
type Place = (String, Vec<u32>);

/// One script that takes something from another: which, from which, what.
type Edge = (u32, Import);

/// Collects while the text search reads the files, so each is read once.
pub struct Reach<'a> {
    change: &'a Change<'a>,
    modules: Modules<'a>,
    targets: Vec<Target>,
    /// By the file that is imported.
    edges: Mutex<HashMap<u32, Vec<Edge>>>,
    direct: Mutex<Vec<Test>>,
    /// Test files that name what changed, by name: one more than is told.
    named: Mutex<BTreeMap<String, Vec<Place>>>,
}

/// What of a file is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Meant {
    All,
    Names(HashSet<String>),
}

impl Meant {
    /// Whether an import of the file takes some of it, and what it gives on.
    fn taken(&self, import: &Import) -> Option<Meant> {
        let mut on = HashSet::new();
        match (&import.taken, self) {
            (Taken::Space(name), _) => {
                on.insert(name.clone());
            }
            (Taken::All, Meant::All) => return Some(Meant::All),
            (Taken::All, Meant::Names(names)) => {
                // `export *` leaves the default out.
                on.extend(
                    names
                        .iter()
                        .filter(|n| !import.passes_on || *n != "default")
                        .cloned(),
                );
            }
            (Taken::Names(taken), _) => {
                let meant = |there: &String| match self {
                    Meant::All => true,
                    Meant::Names(names) => names.contains(there),
                };
                on.extend(
                    taken
                        .iter()
                        .filter(|(there, _)| meant(there))
                        .map(|(_, here)| here.clone()),
                );
            }
        }
        (!on.is_empty()).then_some(Meant::Names(on))
    }

    /// Adds to what is known; `false` when nothing was new.
    fn widen(&mut self, more: Meant) -> bool {
        match (&mut *self, more) {
            (Meant::All, _) => false,
            (held, Meant::All) => {
                *held = Meant::All;
                true
            }
            (Meant::Names(held), Meant::Names(more)) => {
                let before = held.len();
                held.extend(more);
                held.len() > before
            }
        }
    }
}

impl<'a> Reach<'a> {
    pub fn new(change: &'a Change<'a>) -> Reach<'a> {
        let real = std::fs::canonicalize(change.root).ok();
        let scripts = |f: &str| lang_of(f).is_some_and(|l| l.family == SCRIPT);
        Reach {
            modules: Modules::of(change.root, change.text_files),
            targets: real
                .iter()
                .flat_map(|root| {
                    change
                        .files
                        .iter()
                        .filter(|f| !scripts(f))
                        .filter_map(move |f| target(root, f))
                })
                .collect(),
            change,
            edges: Mutex::default(),
            direct: Mutex::default(),
            named: Mutex::default(),
        }
    }

    /// Looks at one file of the project, not one of the change.
    pub fn read(&self, file: &str, text: &[u8], lang: &Lang) {
        if lang.family == SCRIPT {
            let Some(own) = self.modules.at(file) else {
                return;
            };
            for import in imports::script(text) {
                if let Some(of) = self.modules.script(file, &import.from) {
                    crate::lock(&self.edges)
                        .entry(of)
                        .or_default()
                        .push((own, import));
                }
            }
            return;
        }
        if self.targets.is_empty() || !is_test_path(file) {
            return;
        }
        let mut said = None;
        let mut lines = Vec::new();
        for target in self.targets.iter().filter(|t| t.family == lang.family) {
            let said = said.get_or_insert_with(|| told(file, text, lang));
            if let Some(line) = target.named_by(file, text, said)
                && !lines.contains(&line)
            {
                lines.push(line);
            }
        }
        if !lines.is_empty() {
            lines.sort_unstable();
            crate::lock(&self.direct).push(Test {
                file: file.into(),
                lines,
                why: Why::Direct,
            });
        }
    }

    /// The scripts that use `seeds`, through files that give on what they take.
    fn users(
        &self,
        edges: &HashMap<u32, Vec<Edge>>,
        seeds: Vec<(u32, Meant)>,
    ) -> BTreeMap<u32, Vec<Import>> {
        let first: HashSet<u32> = seeds.iter().map(|(f, _)| *f).collect();
        let mut meant: HashMap<u32, Meant> = seeds.iter().cloned().collect();
        let mut open: Vec<u32> = seeds.into_iter().map(|(f, _)| f).collect();
        let mut out: BTreeMap<u32, Vec<Import>> = BTreeMap::new();
        while let Some(file) = open.pop() {
            let Some(now) = meant.get(&file).cloned() else {
                continue;
            };
            for (user, import) in edges.get(&file).into_iter().flatten() {
                // An old name of a changed file is a use of it as well.
                let whole = self.change.names.is_none() && first.contains(&file);
                let taken = now.taken(import).or_else(|| match &import.taken {
                    Taken::Names(names) if whole && !names.is_empty() => Some(Meant::Names(
                        names.iter().map(|(_, here)| here.clone()).collect(),
                    )),
                    Taken::All if whole => Some(Meant::All),
                    _ => None,
                });
                let Some(taken) = taken else { continue };
                if !import.passes_on {
                    let held = out.entry(*user).or_default();
                    if !held.contains(import) {
                        held.push(import.clone());
                    }
                    continue;
                }
                let new = match meant.get_mut(user) {
                    Some(held) => held.widen(taken),
                    None => {
                        meant.insert(*user, taken);
                        true
                    }
                };
                if new && !first.contains(user) {
                    open.push(*user);
                }
            }
        }
        out
    }

    /// Notes a file that holds `name`: in a test that counts, unconfirmed.
    fn name(&self, name: &str, file: &str, found: &Named) {
        let hits = found.hits.iter();
        let lines: Vec<u32> = hits
            .filter(|h| h.test && h.how != How::Declared)
            .map(|h| h.line)
            .take(LINES)
            .collect();
        if lines.is_empty() {
            return;
        }
        let mut named = crate::lock(&self.named);
        let held = named.entry(name.to_string()).or_default();
        if held.len() <= COMMON {
            held.push((file.to_string(), lines));
        }
    }

    /// What the files read say together with the graph and the names found.
    pub fn tests(self, graph: &Graphed<'_>) -> Tests {
        let files = self.change.text_files;
        let listed: HashSet<&str> = files.iter().map(String::as_str).collect();
        let mut all: HashMap<String, Test> = HashMap::new();
        let mut add = |test: Test| match all.get_mut(&test.file) {
            Some(held) if held.why == test.why => {
                held.lines.extend(test.lines);
            }
            Some(held) if held.why < test.why => {}
            _ => {
                all.insert(test.file.clone(), test);
            }
        };
        for test in crate::lock(&self.direct).drain(..) {
            add(test);
        }
        for test in graph.tests(self.change) {
            if listed.contains(test.file.as_str()) {
                add(test);
            }
        }

        let edges = std::mem::take(&mut *crate::lock(&self.edges));
        let real = std::fs::canonicalize(self.change.root).ok();
        let read = |file: &str| -> Vec<u8> {
            let place = real.as_deref().map(|root| text::place(root, file));
            match place {
                Some(text::Place::Here(path, meta)) if meta.len() <= text::MAX_BYTES => {
                    std::fs::read(path).unwrap_or_default()
                }
                _ => Vec::new(),
            }
        };
        for file in self.change.files.iter().filter(|f| is_test_path(f)) {
            if lang_of(file).is_some() && !read(file).is_empty() {
                add(Test {
                    file: file.to_string(),
                    lines: Vec::new(),
                    why: Why::Changed,
                });
            }
        }
        let own = |file: &str| imports::exports(&read(file)).map_or(Meant::All, Meant::Names);
        let seeds: Vec<(u32, Meant)> = self
            .change
            .files
            .iter()
            .filter(|f| lang_of(f).is_some_and(|l| l.family == SCRIPT))
            .filter_map(|f| {
                let meant = match self.change.names {
                    Some(names) => Meant::Names(imports::given_as(&read(f), names)),
                    None => own(f),
                };
                // A deleted file is not listed, but its imports still name it.
                Some((self.modules.at(f)?, meant))
            })
            .collect();
        let users = self.users(&edges, seeds);
        let mut through: BTreeMap<u32, Vec<Test>> = BTreeMap::new();
        for (user, imports) in &users {
            let file = files[*user as usize].as_str();
            if is_test_path(file) {
                add(Test {
                    file: file.into(),
                    lines: places(&read(file), imports),
                    why: Why::Direct,
                });
            }
            for (next, imports) in self.users(&edges, vec![(*user, own(file))]) {
                let test = files[next as usize].as_str();
                if is_test_path(test) {
                    through.entry(*user).or_default().push(Test {
                        file: test.into(),
                        lines: imports.iter().map(|i| i.line).collect(),
                        why: Why::Through(file.into()),
                    });
                }
            }
        }
        for test in through.into_values().flatten() {
            add(test);
        }

        // Names: only those with one definition were looked for.
        let mut common = Vec::new();
        for (name, files) in std::mem::take(&mut *crate::lock(&self.named)) {
            if files.len() > COMMON {
                common.push(name);
                continue;
            }
            for (file, lines) in files {
                add(Test {
                    file,
                    lines,
                    why: Why::Named(name.clone()),
                });
            }
        }
        let mut found: Vec<Test> = all.into_values().collect();
        for test in &mut found {
            test.lines.sort_unstable();
            test.lines.dedup();
        }
        let rank = |why: &Why| match why {
            Why::Changed => 0,
            Why::Direct => 1,
            Why::Through(_) => 2,
            Why::Named(_) => 3,
        };
        found.sort_by(|a, b| {
            rank(&a.why)
                .cmp(&rank(&b.why))
                .then_with(|| a.file.cmp(&b.file))
        });
        Tests { found, common }
    }
}

/// One pass over the text: where the names stand, as far as `keep` leaves them,
/// and the tests of the change.
pub fn search(
    change: &Change<'_>,
    files: &[String],
    names: &[&str],
    family: Option<&str>,
    graph: &Graphed<'_>,
    keep: impl Fn(&str, &str, &mut Named) + Sync,
) -> (Scan, Tests) {
    let reach = Reach::new(change);
    let scan = text::search_each(
        change.root,
        files,
        names,
        family,
        |file, text, lang| reach.read(file, text, lang),
        |name, file, named| {
            reach.name(name, file, named);
            keep(name, file, named);
        },
    );
    let tests = reach.tests(graph);
    (scan, tests)
}

/// Where a file that imports something uses it: `<Name` and `Name(` and the
/// like, else the import.
fn places(text: &[u8], imports: &[Import]) -> Vec<u32> {
    let mut out: Vec<u32> = imports.iter().map(|i| i.line).collect();
    let mut names: Vec<&str> = Vec::new();
    for import in imports {
        if let Taken::Names(taken) = &import.taken {
            names.extend(taken.iter().map(|(_, here)| here.as_str()));
        }
    }
    let last = out.iter().copied().max().unwrap_or_default();
    for (i, line) in text.split(|b| *b == b'\n').enumerate() {
        if out.len() >= LINES + imports.len() {
            break;
        }
        let at = i as u32 + 1;
        let renders = |name: &&str| {
            word_in(line, name).is_some_and(|from| {
                line[..from].ends_with(b"<") || line[from + name.len()..].starts_with(b"(")
            })
        };
        if at > last && names.iter().any(renders) {
            out.push(at);
        }
    }
    out
}

/// What the graph holds about it.
pub struct Graphed<'a> {
    pub root: &'a str,
    pub nodes: &'a [Node],
    pub links: &'a [Link],
    pub index: &'a CallIndex,
}

impl Graphed<'_> {
    fn tests(&self, change: &Change<'_>) -> Vec<Test> {
        let mut meant: HashSet<&str> = HashSet::new();
        for node in self.nodes {
            let Some(file) = node.file() else { continue };
            if !change.files.contains(rel(self.root, file).as_str()) {
                continue;
            }
            let named =
                |names: &HashSet<String>| is_definition(node) && names.contains(simple_name(node));
            if change.names.is_none_or(named) {
                meant.extend(node.id.as_deref());
            }
        }
        let mut out = Vec::new();
        let mut users: BTreeMap<&str, String> = BTreeMap::new();
        for link in self.links {
            let relation = link.relation.as_deref().unwrap_or_default();
            if matches!(relation, "contains" | "method" | "re_exports") {
                continue;
            }
            // The stored ends have no direction; the line stands in the file
            // that uses the other.
            let user = match (link.source.as_deref(), link.target.as_deref()) {
                (user, Some(used)) if meant.contains(used) => user,
                (Some(used), user) if meant.contains(used) => user,
                _ => continue,
            };
            let Some(file) = link.source_file.as_deref().filter(|f| !f.is_empty()) else {
                continue;
            };
            let file = rel(self.root, file);
            if change.files.contains(file.as_str()) {
                continue;
            }
            let line = link.source_location.as_deref().and_then(line_of);
            if is_test_path(&file) {
                out.push(Test {
                    file,
                    lines: line.into_iter().collect(),
                    why: Why::Direct,
                });
            } else if relation == "calls"
                && let Some(user) = user
            {
                users.insert(user, file);
            }
        }
        for (id, through) in users {
            for site in self.index.by_id.get(id).into_iter().flatten() {
                let file = rel(self.root, &site.file);
                if is_test_path(&file) {
                    out.push(Test {
                        file,
                        lines: line_of(&site.location).into_iter().collect(),
                        why: Why::Through(through.clone()),
                    });
                }
            }
        }
        out
    }
}

impl Test {
    fn row(&self) -> String {
        let mut row = format!("    - {}", self.file);
        let lines = self.lines.iter().take(LINES);
        let lines: Vec<String> = lines.map(|l| format!("L{l}")).collect();
        if !lines.is_empty() {
            row.push_str(&format!(":{}", lines.join(",")));
        }
        match &self.why {
            Why::Changed => row.push_str(" (part of the change)"),
            Why::Through(file) => row.push_str(&format!(" (through {file})")),
            Why::Named(name) => row.push_str(&format!(" ({name})")),
            Why::Direct => {}
        }
        row
    }
}

impl Tests {
    /// The block of an answer; `rest` makes the line of what is not shown.
    pub(crate) fn render(&self, size: Size, rest: impl Fn(usize, usize) -> String) -> Vec<String> {
        type Of = fn(&Why) -> bool;
        let kinds: [(&str, Of, usize); 3] = [
            (
                "they import, render or call it",
                |w| matches!(w, Why::Changed | Why::Direct),
                1400,
            ),
            (
                "one step further: they use code that uses it",
                |w| matches!(w, Why::Through(_)),
                500,
            ),
            (
                "not confirmed: only the name stands there",
                |w| matches!(w, Why::Named(_)),
                400,
            ),
        ];
        let mut out = Vec::new();
        for (head, of, share) in kinds {
            let rows = self.found.iter().filter(|t| of(&t.why)).map(Test::row);
            let rows: Vec<String> = rows.collect();
            if rows.is_empty() {
                continue;
            }
            out.push(format!("  {head} ({}):", rows.len()));
            size.add(&mut out, rows, share, |left, all| {
                format!("  {}", rest(left, all))
            });
        }
        if !self.common.is_empty() {
            let shown: Vec<&str> = self.common.iter().take(8).map(String::as_str).collect();
            let more = self.common.len() - shown.len();
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            out.push(format!(
                "  Names in over {COMMON} test files say nothing and are left out: {}{more}.",
                shown.join(", ")
            ));
        }
        out
    }
}
