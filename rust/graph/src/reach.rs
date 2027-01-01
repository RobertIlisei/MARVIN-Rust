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

/// A name that stands in more test files than this tells nothing, and a helper
/// that more of them use is named with their number.
const COMMON: usize = 25;
/// Lines and functions given for one file.
const LINES: usize = 4;
const NEAR: usize = 3;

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
    /// The changed files it uses, as places in `Tests::files`.
    pub of: Vec<usize>,
    /// The functions around its lines, where that is known.
    pub near: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tests {
    /// By kind, then those of files that few tests use, then by file.
    pub found: Vec<Test>,
    /// What was asked about, in order.
    pub files: Vec<String>,
    /// Names that stand in too many tests to mean anything.
    pub common: Vec<String>,
    /// Files of the tests that very many others use, and how many.
    pub helpers: Vec<(String, usize)>,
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
    /// See `Change::why`.
    at: usize,
    family: &'static str,
    /// Its path without the ending, in parts; without `__init__`.
    path: Vec<String>,
    package: Option<String>,
    /// Names it declares for others.
    names: Vec<String>,
    /// The folder of a Rust crate, and the name its users write.
    krate: Option<(String, String)>,
}

fn target(root: &std::path::Path, file: &str, at: usize) -> Option<Target> {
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
        at,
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

    /// Whether `text` holds the word without which it cannot name this file:
    /// most tests do not, and their imports need not be read.
    fn may_stand_in(&self, file: &str, text: &[u8]) -> bool {
        let word = match (self.family, &self.krate) {
            ("JVM" | "C", _) => stem(&self.file),
            ("Rust", Some((dir, name))) if !file.starts_with(dir.as_str()) => name,
            _ => return true,
        };
        memchr::memmem::find(text, word.as_bytes()).is_some()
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

/// A type that is asked about, or one that implements or extends it: who uses
/// a member uses the type.
pub struct Type {
    pub file: String,
    pub name: String,
    pub heir: bool,
}

/// What is asked about: whole files, or some names of one file.
pub struct Change<'a> {
    pub root: &'a str,
    pub text_files: &'a [String],
    pub files: &'a HashSet<&'a str>,
    /// `None`: everything the files hold.
    pub names: Option<&'a HashSet<String>>,
    pub types: &'a [Type],
}

impl Change<'_> {
    fn in_order(&self) -> Vec<&str> {
        let mut files: Vec<&str> = self.files.iter().copied().collect();
        files.sort_unstable();
        files
    }

    /// Why a test is one of the change that uses the file at `at`: first come
    /// the files, then the types.
    fn test(&self, at: usize, file: String, lines: Vec<u32>) -> Test {
        match at.checked_sub(self.files.len()).map(|at| &self.types[at]) {
            Some(heir) => Test::new(file, lines, Why::Through(heir.file.clone())),
            None => Test {
                of: vec![at],
                ..Test::new(file, lines, Why::Direct)
            },
        }
    }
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
    /// `family`: the only one whose files will be read, when there is one.
    pub fn new(change: &'a Change<'a>, family: Option<&str>) -> Reach<'a> {
        let real = std::fs::canonicalize(change.root).ok();
        let scripts = |f: &str| lang_of(f).is_some_and(|l| l.family == SCRIPT);
        // Who uses a script that implements something, its imports say.
        let heirs = change.types.iter().enumerate();
        let heirs = heirs
            .filter(|(_, t)| t.heir && !change.files.contains(t.file.as_str()))
            .map(|(at, t)| (change.files.len() + at, t.file.as_str()));
        Reach {
            modules: if family.is_none_or(|f| f == SCRIPT) {
                Modules::of(change.root, change.text_files)
            } else {
                Modules::of(change.root, &[])
            },
            targets: change
                .in_order()
                .into_iter()
                .enumerate()
                .chain(heirs)
                .filter(|(_, f)| !scripts(f))
                .filter_map(|(at, f)| target(real.as_deref()?, f, at))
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
        let mut found: Option<Test> = None;
        let here = |t: &&Target| t.family == lang.family && t.may_stand_in(file, text);
        for target in self.targets.iter().filter(here) {
            let said = said.get_or_insert_with(|| told(file, text, lang));
            let Some(line) = target.named_by(file, text, said) else {
                continue;
            };
            let test = self.change.test(target.at, file.into(), vec![line]);
            match &mut found {
                Some(held) if held.why <= test.why => {
                    if held.why == test.why {
                        held.lines.extend(test.lines);
                        held.of.extend(test.of);
                    }
                }
                _ => found = Some(test),
            }
        }
        if let Some(test) = found {
            crate::lock(&self.direct).push(test);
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
        let add = |all: &mut HashMap<String, Test>, test: Test| match all.get_mut(&test.file) {
            Some(held) if held.why == test.why => {
                held.lines.extend(test.lines);
                held.of.extend(test.of);
            }
            Some(held) if held.why < test.why => {}
            _ => {
                all.insert(test.file.clone(), test);
            }
        };
        for test in crate::lock(&self.direct).drain(..) {
            add(&mut all, test);
        }
        for test in graph.tests(self.change) {
            if listed.contains(test.file.as_str()) {
                add(&mut all, test);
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
                add(
                    &mut all,
                    Test::new(file.to_string(), Vec::new(), Why::Changed),
                );
            }
        }
        let own = |file: &str| imports::exports(&read(file)).map_or(Meant::All, Meant::Names);
        let asked = self.change.in_order();
        let seeds: Vec<(usize, u32, Meant)> = asked
            .iter()
            .enumerate()
            .filter(|(_, f)| lang_of(f).is_some_and(|l| l.family == SCRIPT))
            .filter_map(|(at, f)| {
                let meant = match self.change.names {
                    Some(names) => Meant::Names(imports::given_as(&read(f), names)),
                    None => own(f),
                };
                // A deleted file is not listed, but its imports still name it.
                Some((at, self.modules.at(f)?, meant))
            })
            .collect();
        // Each on its own: which one brings a test is part of the answer.
        let mut users: BTreeMap<u32, (Vec<Import>, Vec<usize>)> = BTreeMap::new();
        for (at, file, meant) in seeds {
            for (user, imports) in self.users(&edges, vec![(file, meant)]) {
                let (held, of) = users.entry(user).or_default();
                of.push(at);
                for import in imports {
                    if !held.contains(&import) {
                        held.push(import);
                    }
                }
            }
        }
        let mut through: BTreeMap<u32, Vec<Test>> = BTreeMap::new();
        for (user, (imports, of)) in &users {
            let file = files[*user as usize].as_str();
            if is_test_path(file) {
                add(
                    &mut all,
                    Test {
                        of: of.clone(),
                        ..Test::new(file.into(), places(&read(file), imports), Why::Direct)
                    },
                );
            }
            for (next, imports) in self.users(&edges, vec![(*user, own(file))]) {
                let test = files[next as usize].as_str();
                if is_test_path(test) {
                    let lines = imports.iter().map(|i| i.line).collect();
                    let test = Test::new(test.into(), lines, Why::Through(file.into()));
                    through.entry(*user).or_default().push(test);
                }
            }
        }
        for test in through.into_values().flatten() {
            add(&mut all, test);
        }

        // What a listed test file gives to other tests. Of scripts, the imports
        // have said it.
        let helps = |t: &&Test| {
            t.why == Why::Direct && lang_of(&t.file).is_some_and(|l| l.family != SCRIPT)
        };
        let helpers = all.values().filter(helps).map(|t| t.file.clone());
        let helpers: HashSet<String> = helpers.collect();
        let (helped, names) = graph.helped(&helpers, self.change);
        let mut usable: HashMap<(String, String), bool> = HashMap::new();
        for test in helped {
            let Why::Through(helper) = &test.why else {
                continue;
            };
            let pair = (test.file.clone(), helper.clone());
            let usable = *usable.entry(pair).or_insert_with_key(|(file, helper)| {
                let names = names.get(helper).map_or(&[][..], Vec::as_slice);
                listed.contains(file.as_str()) && can_use(file, &read(file), helper, names)
            });
            if usable {
                add(&mut all, test);
            }
        }

        // Names: only those with one definition were looked for.
        let mut common = Vec::new();
        for (name, files) in std::mem::take(&mut *crate::lock(&self.named)) {
            if files.len() > COMMON {
                common.push(name);
                continue;
            }
            for (file, lines) in files {
                add(&mut all, Test::new(file, lines, Why::Named(name.clone())));
            }
        }
        let mut helped: BTreeMap<String, usize> = BTreeMap::new();
        for test in all.values() {
            if let Why::Through(file) = &test.why
                && helpers.contains(file)
            {
                *helped.entry(file.clone()).or_default() += 1;
            }
        }
        helped.retain(|_, n| *n > COMMON);
        all.retain(|_, t| !matches!(&t.why, Why::Through(f) if helped.contains_key(f)));
        let mut found: Vec<Test> = all.into_values().collect();
        for test in &mut found {
            test.lines.sort_unstable();
            test.lines.dedup();
            test.of.sort_unstable();
            test.of.dedup();
        }
        let mut out = Tests {
            found,
            files: asked.iter().map(|f| f.to_string()).collect(),
            common,
            helpers: helped.into_iter().collect(),
        };
        let brought = out.brought();
        let rank = |why: &Why| match why {
            Why::Changed => 0,
            Why::Direct => 1,
            Why::Through(_) => 2,
            Why::Named(_) => 3,
        };
        let fewest = |t: &Test| t.of.iter().map(|at| brought[*at]).min();
        out.found.sort_by(|a, b| {
            rank(&a.why)
                .cmp(&rank(&b.why))
                .then_with(|| fewest(a).cmp(&fewest(b)))
                .then_with(|| a.file.cmp(&b.file))
        });
        out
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
    let reach = Reach::new(change, family);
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
        let asked = change.in_order();
        let asked: HashMap<&str, usize> = asked.iter().enumerate().map(|(i, f)| (*f, i)).collect();
        let mut meant: HashMap<&str, usize> = HashMap::new();
        for node in self.nodes {
            let (Some(file), Some(id)) = (node.file(), node.id.as_deref()) else {
                continue;
            };
            // The name first: it leaves few files to compare.
            let named =
                |names: &HashSet<String>| names.contains(simple_name(node)) && is_definition(node);
            if change.names.is_none_or(named)
                && let Some(at) = asked.get(rel(self.root, file).as_str())
            {
                meant.insert(id, *at);
                continue;
            }
            for (i, of) in change.types.iter().enumerate() {
                if file.ends_with(&of.file)
                    && rel(self.root, file) == of.file
                    && (of.heir && node.name() == of.name
                        || self.index.class_of.get(id).is_some_and(|c| **c == *of.name))
                {
                    let own = asked.get(of.file.as_str()).filter(|_| !of.heir);
                    meant.insert(id, own.copied().unwrap_or(change.files.len() + i));
                    break;
                }
            }
        }
        // A few names are found faster by looking at each.
        let few: Vec<(&str, usize)> = match meant.len() {
            0..=8 => meant.iter().map(|(id, at)| (*id, *at)).collect(),
            _ => Vec::new(),
        };
        let is_meant = |id: &str| match meant.len() {
            0..=8 => few.iter().find(|(m, _)| *m == id).map(|(_, at)| *at),
            _ => meant.get(id).copied(),
        };
        let mut out = Vec::new();
        let mut users: BTreeMap<&str, String> = BTreeMap::new();
        for link in self.links {
            let relation = link.relation.as_deref().unwrap_or_default();
            if matches!(relation, "contains" | "method" | "re_exports") {
                continue;
            }
            // The stored ends have no direction; the line stands in the file
            // that uses the other.
            let (source, target) = (link.source.as_deref(), link.target.as_deref());
            let (user, at) = if let Some(at) = target.and_then(is_meant) {
                (source, at)
            } else if let Some(at) = source.and_then(is_meant) {
                (target, at)
            } else {
                continue;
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
                out.push(change.test(at, file, line.into_iter().collect()));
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
                    let line = line_of(&site.location).into_iter().collect();
                    out.push(Test::new(file, line, Why::Through(through.clone())));
                }
            }
        }
        out
    }
}

impl<'a> Graphed<'a> {
    /// The tests that the graph links to a file of `helpers`, which are tests
    /// themselves, and the names that each helper defines outside of a type.
    fn helped(
        &self,
        helpers: &HashSet<String>,
        change: &Change<'_>,
    ) -> (Vec<Test>, HashMap<String, Vec<&'a str>>) {
        let (mut out, mut names) = (Vec::new(), HashMap::new());
        if helpers.is_empty() {
            return (out, names);
        }
        let mut of: HashMap<&str, &str> = HashMap::new();
        for node in self.nodes {
            if let (Some(file), Some(id)) = (node.file(), node.id.as_deref())
                && let Some(helper) = helpers.get(&rel(self.root, file))
            {
                of.insert(id, helper);
                let member = node.name().starts_with('.') || self.index.class_of.contains_key(id);
                if is_definition(node) && !member {
                    let held: &mut Vec<&str> = names.entry(helper.clone()).or_default();
                    held.push(simple_name(node));
                }
            }
        }
        for link in self.links {
            let relation = link.relation.as_deref().unwrap_or_default();
            if matches!(relation, "contains" | "method" | "re_exports") {
                continue;
            }
            let ends = [link.target.as_deref(), link.source.as_deref()];
            let Some(helper) = ends.into_iter().flatten().find_map(|id| of.get(id)) else {
                continue;
            };
            let file = rel(self.root, link.source_file.as_deref().unwrap_or_default());
            if file == **helper || change.files.contains(file.as_str()) || !is_test_path(&file) {
                continue;
            }
            let line = link.source_location.as_deref().and_then(line_of);
            let through = Why::Through(helper.to_string());
            out.push(Test::new(file, line.into_iter().collect(), through));
        }
        (out, names)
    }
}

/// Whether the test `file` can mean `helper`, a file of the tests that defines
/// `names`. The graph links a method by its name, also where neither the type
/// nor the module is named, and in Rust into another crate.
fn can_use(file: &str, text: &[u8], helper: &str, names: &[&str]) -> bool {
    let path = helper.rsplit_once('.').map_or(helper, |(path, _)| path);
    let module = stem(path.strip_suffix("/mod").unwrap_or(path));
    if helper.ends_with(".rs") {
        let (file, helper) = (format!("/{file}"), format!("/{helper}"));
        let in_tests = helper.split_once("/tests/");
        let krate = in_tests.or_else(|| helper.split_once("/src/"));
        let same = krate.is_none_or(|(dir, _)| file.starts_with(&format!("{dir}/")));
        // Cargo builds each file of `tests/` as a crate of its own.
        let alone = in_tests.is_some_and(|(_, inner)| !inner.contains('/'));
        let declared = || word_in(text, &format!("mod {module}")).is_some();
        if !same || alone && !declared() {
            return false;
        }
    }
    let mut named = names.iter().copied().chain([module]);
    named.any(|name| word_in(text, name).is_some())
}

impl Test {
    fn new(file: String, lines: Vec<u32>, why: Why) -> Test {
        Test {
            file,
            lines,
            why,
            of: Vec::new(),
            near: Vec::new(),
        }
    }

    pub(crate) fn row(&self) -> String {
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
        if !self.near.is_empty() {
            row.push_str(&format!("  (near {})", Size::Short.names(&self.near, NEAR)));
        }
        row
    }
}

impl Tests {
    /// How many tests outside the change use each of `files`.
    pub(crate) fn brought(&self) -> Vec<usize> {
        let mut out = vec![0; self.files.len()];
        for at in self.found.iter().flat_map(|t| &t.of) {
            out[*at] += 1;
        }
        out
    }

    /// The tests that are not listed because very many use one helper.
    pub(crate) fn through_helpers(&self) -> impl Iterator<Item = String> {
        self.helpers.iter().map(|(file, n)| {
            format!(
                "  {n} more test file(s) use {file}: ask graph_lookup kind 'tests' for that file."
            )
        })
    }

    /// The block of an answer; `it` is what they use, and `rest` makes the line
    /// of what is not shown.
    pub(crate) fn render(
        &self,
        size: Size,
        it: &str,
        rest: impl Fn(usize, usize) -> String,
    ) -> Vec<String> {
        type Of = fn(&Why) -> bool;
        let use_it = format!("they import, render or call {it}");
        let kinds: [(&str, Of, usize); 3] = [
            (&use_it, |w| matches!(w, Why::Changed | Why::Direct), 1400),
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
        out.extend(self.through_helpers());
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
