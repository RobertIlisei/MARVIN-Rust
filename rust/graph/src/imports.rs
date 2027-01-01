//! The import statements of a file, as they stand now, and the file each one
//! means. The graph knows those its last build saw.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::fsx;
use regex::bytes::{Captures, Regex};
use serde_json::Value;

use crate::text::{self, Place};

/// What an import takes from the other file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// The whole module: `* as x`, `import("…")`, a mock of it.
    All,
    /// `export * as forms from "…"`.
    Space(String),
    /// Name there, name here.
    Names(Vec<(String, String)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub line: u32,
    pub from: String,
    pub taken: Taken,
    /// The file gives it on under the second name.
    pub passes_on: bool,
}

pub const SCRIPT: &str = "JavaScript/TypeScript";
const ENDINGS: &[&str] = &[
    ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".vue", ".svelte", ".astro",
];

/// For [`openings`], as [`GIVEN`] is.
static STATEMENT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"(?m-u)\A[ \t]*(?:import\s+(?:type\s+)?([^'"`;()=]+?)\s*from\s*|(import)\s*|export\s+(?:type\s+)?(\{[^}'"`;]*\}|\*(?:\s*as\s+[\w$]+)?)\s*from\s*)["']([^"'\n]+)["']"#,
    )
    .ok()
});
/// `import("…")`, `require("…")`, and what the test runners take a path in.
static CALLED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"(?m-u)\b(?:import|require|mock|doMock|importActual|importMock|requireActual|requireMock)\s*(?:<[^()"'`;]*>)?\(\s*(?:/\*[^*]*\*/\s*)?["'`]([^"'`\n$]+)["'`]"#,
    )
    .ok()
});
/// `export { a as b }` and `export default a`: with an import of `a` it is
/// given on.
static GIVEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"(?m-u)\A[ \t]*export\s+(?:(?:type\s+)?\{([^}'"`;]*)\}|default\s+([\w$]+)[ \t]*;?[ \t]*$)"#,
    )
    .ok()
});
static DECLARED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?m-u)^[ \t]*export\s+(?:declare\s+)?(default\b)?\s*(?:abstract\s+|async\s+)*(?:(?:function\s*\*?|class|const\s+enum|const|let|var|enum|interface|type|namespace)\s+([\w$]+))?",
    )
    .ok()
});

/// Where `re` matches at the start of a line that opens with `import` or
/// `export`, and from which byte: only those lines are looked at closely.
fn openings<'t>(re: &Regex, text: &'t [u8]) -> Vec<(usize, Captures<'t>)> {
    let (mut out, mut end) = (Vec::new(), 0);
    for at in memchr::memmem::find_iter(text, b"port") {
        let before = &text[..at];
        let Some(before) = [b"im", b"ex"].iter().find_map(|w| before.strip_suffix(*w)) else {
            continue;
        };
        let blank = before
            .iter()
            .rev()
            .take_while(|b| matches!(b, b' ' | b'\t'));
        let start = before.len() - blank.count();
        if start < end || (start > 0 && text[start - 1] != b'\n') {
            continue;
        }
        if let Some(found) = re.captures(&text[start..]) {
            end = start + found.get(0).map_or(0, |m| m.end());
            out.push((start, found));
        }
    }
    out
}

fn words(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `a, b as c, type d` → name there, name here.
fn pairs(list: &str) -> Vec<(String, String)> {
    let list: Vec<&str> = list
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect();
    let list = list.join(" ");
    list.split(',')
        .filter_map(|item| {
            let mut parts: Vec<&str> = item.split_whitespace().collect();
            if parts.len() > 1 && parts[0] == "type" && parts[1] != "as" {
                parts.remove(0);
            }
            match parts.as_slice() {
                [one] => Some((one.to_string(), one.to_string())),
                [there, "as", here] => Some((there.to_string(), here.to_string())),
                _ => None,
            }
        })
        .collect()
}

/// `React, { useState as s }`, `* as all`, `Page`.
fn clause(text: &str) -> Taken {
    if text.contains('*') {
        return Taken::All;
    }
    let (first, list) = match text.split_once('{') {
        Some((first, rest)) => (first, rest.split('}').next().unwrap_or_default()),
        None => (text, ""),
    };
    let mut names = pairs(list);
    let first = first.trim().trim_end_matches(',').trim();
    if !first.is_empty() {
        names.push(("default".into(), first.into()));
    }
    Taken::Names(names)
}

/// Whether a comment starts the line that holds `at`.
fn in_comment(text: &[u8], at: usize) -> bool {
    let from = memchr::memrchr(b'\n', &text[..at]).map_or(0, |n| n + 1);
    let line = text[from..].trim_ascii_start();
    line.starts_with(b"//") || line.starts_with(b"*") || line.starts_with(b"/*")
}

struct Lines<'a> {
    text: &'a [u8],
    at: usize,
    line: u32,
}

impl Lines<'_> {
    /// The line of a byte; the bytes are asked for in order.
    fn of(&mut self, at: usize) -> u32 {
        self.line += memchr::memchr_iter(b'\n', &self.text[self.at..at]).count() as u32;
        self.at = at;
        self.line
    }
}

/// The imports of a script or a component file.
pub fn script(text: &[u8]) -> Vec<Import> {
    let (Some(statement), Some(called), Some(given)) = (&*STATEMENT, &*CALLED, &*GIVEN) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut lines = Lines {
        text,
        at: 0,
        line: 1,
    };
    for (at, found) in openings(statement, text) {
        let Some((whole, from)) = found.get(0).zip(found.get(4)) else {
            continue;
        };
        let passed = found.get(3).map(|list| words(list.as_bytes()));
        let taken = match (&passed, found.get(1)) {
            (Some(list), _) => match list.split_once('{') {
                Some((_, names)) => Taken::Names(pairs(names.trim_end_matches('}'))),
                None => match list.split_whitespace().next_back() {
                    Some(name) if name != "*" => Taken::Space(name.into()),
                    _ => Taken::All,
                },
            },
            (None, Some(names)) => clause(&words(names.as_bytes())),
            (None, None) => Taken::All,
        };
        // The spaces before it may hold empty lines.
        let start = at + whole.end() - whole.as_bytes().trim_ascii_start().len();
        out.push(Import {
            line: lines.of(start),
            from: words(from.as_bytes()),
            taken,
            passes_on: passed.is_some(),
        });
    }
    let mut lines = Lines {
        text,
        at: 0,
        line: 1,
    };
    for found in called.captures_iter(text) {
        let Some((whole, from)) = found.get(0).zip(found.get(1)) else {
            continue;
        };
        if !in_comment(text, whole.start()) {
            out.push(Import {
                line: lines.of(whole.start()),
                from: words(from.as_bytes()),
                taken: Taken::All,
                passes_on: false,
            });
        }
    }
    // Here, name given on.
    let mut passed: Vec<(String, String)> = Vec::new();
    for (at, found) in openings(given, text) {
        if let Some(name) = found.get(2) {
            passed.push((words(name.as_bytes()), "default".into()));
        } else if let Some((whole, list)) = found.get(0).zip(found.get(1))
            && !text[at + whole.end()..]
                .trim_ascii_start()
                .starts_with(b"from")
        {
            passed.extend(pairs(&words(list.as_bytes())));
        }
    }
    if !passed.is_empty() {
        let mut more = Vec::new();
        for import in out.iter().filter(|i| !i.passes_on) {
            let Taken::Names(names) = &import.taken else {
                continue;
            };
            let on: Vec<(String, String)> = names
                .iter()
                .flat_map(|(there, here)| {
                    let given = passed.iter().filter(move |(local, _)| local == here);
                    given.map(move |(_, out)| (there.clone(), out.clone()))
                })
                .collect();
            if !on.is_empty() {
                more.push(Import {
                    taken: Taken::Names(on),
                    passes_on: true,
                    ..import.clone()
                });
            }
        }
        out.extend(more);
    }
    out
}

/// `names` of a script and what it exports each of them as.
pub fn given_as(text: &[u8], names: &HashSet<String>) -> HashSet<String> {
    let mut out = names.clone();
    let (Some(declared), Some(given)) = (&*DECLARED, &*GIVEN) else {
        return out;
    };
    let default = |found: &Captures<'_>, n: usize| {
        found
            .get(n)
            .is_some_and(|name| names.contains(&words(name.as_bytes())))
    };
    let declared = declared
        .captures_iter(text)
        .any(|found| found.get(1).is_some() && default(&found, 2));
    for (_, found) in openings(given, text) {
        if default(&found, 2) {
            out.insert("default".into());
        } else if let Some(list) = found.get(1) {
            let list = pairs(&words(list.as_bytes())).into_iter();
            out.extend(list.filter(|(here, _)| names.contains(here)).map(|p| p.1));
        }
    }
    if declared {
        out.insert("default".into());
    }
    out
}

/// The names a script exports itself; `None` when they cannot be told.
pub fn exports(text: &[u8]) -> Option<HashSet<String>> {
    let (declared, given) = (DECLARED.as_ref()?, GIVEN.as_ref()?);
    let mut out = HashSet::new();
    for found in declared.captures_iter(text) {
        if found.get(1).is_some() {
            out.insert("default".into());
        } else if let Some(name) = found.get(2) {
            out.insert(words(name.as_bytes()));
        }
    }
    for (_, found) in openings(given, text) {
        if found.get(2).is_some() {
            out.insert("default".into());
        } else if let Some(list) = found.get(1) {
            out.extend(pairs(&words(list.as_bytes())).into_iter().map(|p| p.1));
        }
    }
    // `export const { a } = …` and `module.exports = …` name nothing here.
    let open = |what: &[u8]| memchr::memmem::find(text, what).is_some();
    let unknown = open(b"export const {") || open(b"export const [") || open(b"module.exports");
    (!unknown && !out.is_empty()).then_some(out)
}

/// `a/./b/../c` → `a/c`; nothing when it leads out of the project.
fn tidy(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

pub fn folder(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn beside(dir: &str, rest: &str) -> Option<String> {
    tidy(&format!("{dir}/{rest}"))
}

/// Comments and the comma before a closing bracket, which `tsconfig.json` may
/// have, taken out.
fn plain_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                let mut last = ' ';
                chars.next();
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ('}' | ']', _) => {
                let end = out.trim_end().trim_end_matches(',').len();
                out.truncate(end);
                out.push(c);
            }
            _ => {
                quoted = c == '"';
                out.push(c);
            }
        }
    }
    out
}

/// `@/*` → `src/*`, for the files under `dir`.
struct Alias {
    dir: String,
    before: String,
    after: String,
    to: Vec<String>,
}

/// The files of the project, and what the project says about names of modules.
pub struct Modules<'a> {
    files: HashMap<&'a str, u32>,
    aliases: Vec<Alias>,
    /// `baseUrl`: the folder it stands for the files under `dir`.
    bases: Vec<(String, String)>,
    /// The packages of the repository: name and folder.
    packages: HashMap<String, String>,
}

/// More are not read: a repository can hold any number.
const CONFIGS: usize = 400;
const CONFIG_BYTES: u64 = 256 * 1024;

impl<'a> Modules<'a> {
    pub fn of(root: &str, files: &'a [String]) -> Modules<'a> {
        let mut out = Modules {
            files: files
                .iter()
                .enumerate()
                .map(|(i, f)| (f.as_str(), i as u32))
                .collect(),
            aliases: Vec::new(),
            bases: Vec::new(),
            packages: HashMap::new(),
        };
        let Ok(root) = std::fs::canonicalize(root) else {
            return out;
        };
        let config = |file: &&String| {
            let name = file.rsplit('/').next().unwrap_or_default();
            name == "package.json"
                || name == "jsconfig.json"
                || (name.starts_with("tsconfig") && name.ends_with(".json"))
        };
        for file in files.iter().filter(config).take(CONFIGS) {
            if let Some(value) = read_json(&root, file) {
                out.configured(file, &value);
            }
        }
        // The nearest one counts, and of its patterns the longest.
        out.aliases
            .sort_by_key(|a| std::cmp::Reverse((a.dir.len(), a.before.len())));
        out.bases
            .sort_by_key(|(dir, _)| std::cmp::Reverse(dir.len()));
        out
    }

    fn configured(&mut self, file: &str, value: &Value) {
        let dir = folder(file);
        if file.ends_with("package.json") {
            if let Some(name) = value["name"].as_str().filter(|n| !n.is_empty()) {
                self.packages.insert(name.into(), dir.into());
            }
            return;
        }
        let options = &value["compilerOptions"];
        let base = options["baseUrl"].as_str().and_then(|b| beside(dir, b));
        if let Some(base) = &base {
            self.bases.push((dir.into(), base.clone()));
        }
        let from = base.unwrap_or_else(|| dir.to_string());
        for (pattern, to) in options["paths"].as_object().into_iter().flatten() {
            let (before, after) = pattern.split_once('*').unwrap_or((pattern, ""));
            let to = to.as_array().into_iter().flatten();
            self.aliases.push(Alias {
                dir: dir.into(),
                before: before.into(),
                after: after.into(),
                to: to
                    .filter_map(Value::as_str)
                    .filter_map(|t| beside(&from, t))
                    .collect(),
            });
        }
    }

    /// The place of a file in the list the modules were made of.
    pub fn at(&self, file: &str) -> Option<u32> {
        self.files.get(file).copied()
    }

    /// The file a path without its ending means.
    fn ended(&self, path: &str) -> Option<u32> {
        if let Some(found) = self.at(path) {
            return Some(found);
        }
        // `./a.js` is written for `a.ts`.
        let bare = [".js", ".jsx", ".mjs", ".cjs"]
            .iter()
            .find_map(|e| path.strip_suffix(e));
        let of = |stem: &str| ENDINGS.iter().find_map(|e| self.at(&format!("{stem}{e}")));
        let index = if path.is_empty() {
            "index".to_string()
        } else {
            format!("{path}/index")
        };
        of(path)
            .or_else(|| bare.and_then(of))
            .or_else(|| of(&index))
    }

    /// What `from "…"` in a script means, when it is a file of the project.
    pub fn script(&self, file: &str, from: &str) -> Option<u32> {
        // `./a.svg?raw`
        let from = from.split('?').next().unwrap_or_default();
        if from.starts_with('.') {
            return self.ended(&beside(folder(file), from)?);
        }
        let under = |dir: &str| {
            dir.is_empty()
                || file
                    .strip_prefix(dir)
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        for alias in self.aliases.iter().filter(|a| under(&a.dir)) {
            let Some(star) = from
                .strip_prefix(alias.before.as_str())
                .and_then(|rest| rest.strip_suffix(alias.after.as_str()))
            else {
                continue;
            };
            let found = alias
                .to
                .iter()
                .find_map(|to| self.ended(&to.replacen('*', star, 1)));
            if found.is_some() {
                return found;
            }
        }
        for (dir, base) in &self.bases {
            if under(dir)
                && let Some(found) = beside(base, from).and_then(|p| self.ended(&p))
            {
                return Some(found);
            }
        }
        // `@shop/ui/button` in a repository of several packages.
        let mut name = from;
        loop {
            if let Some(dir) = self.packages.get(name) {
                let rest = from[name.len()..].trim_start_matches('/');
                let tries = [rest.to_string(), format!("src/{rest}")];
                return tries.iter().find_map(|r| self.ended(&beside(dir, r)?));
            }
            name = name.rsplit_once('/')?.0;
        }
    }
}

fn read_json(root: &Path, file: &str) -> Option<Value> {
    let Place::Here(path, _) = text::place(root, file) else {
        return None;
    };
    serde_json::from_str(&plain_json(&fsx::read_small(&path, CONFIG_BYTES)?)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[(&str, &str)]) -> Taken {
        Taken::Names(
            list.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        )
    }

    #[test]
    fn every_way_to_import_is_read() {
        let text = br#"import React, { useState as s, type Ref } from "react";
import Page from './Page';
import * as all from "./all";
import type { Shape } from "./shape";
import "./style.css";
import {
  One, // the first
  Two as Second,
} from "@/numbers";
export { Dialog, Old as New } from "./dialog";
export * from "./badge";
export * as forms from "./forms";
const lazy = React.lazy(() => import("./Lazy"));
vi.mock("./mocked", () => ({}));
const real = await vi.importActual<typeof import("./typed")>("./typed");
// import("./not")
const from = "x"; const y = 'z';
"#;
        let found: Vec<(u32, String, Taken, bool)> = script(text)
            .into_iter()
            .map(|i| (i.line, i.from, i.taken, i.passes_on))
            .collect();
        let want = [
            (
                1,
                "react",
                names(&[("useState", "s"), ("Ref", "Ref"), ("default", "React")]),
                false,
            ),
            (2, "./Page", names(&[("default", "Page")]), false),
            (3, "./all", Taken::All, false),
            (4, "./shape", names(&[("Shape", "Shape")]), false),
            (5, "./style.css", Taken::All, false),
            (
                6,
                "@/numbers",
                names(&[("One", "One"), ("Two", "Second")]),
                false,
            ),
            (
                10,
                "./dialog",
                names(&[("Dialog", "Dialog"), ("Old", "New")]),
                true,
            ),
            (11, "./badge", Taken::All, true),
            (12, "./forms", Taken::Space("forms".into()), true),
            (13, "./Lazy", Taken::All, false),
            (14, "./mocked", Taken::All, false),
            (15, "./typed", Taken::All, false),
        ]
        .map(|(l, f, t, p)| (l, f.to_string(), t, p));
        assert_eq!(found, want);
    }

    #[test]
    fn a_name_imported_and_exported_is_given_on() {
        let text = b"import { A, B } from './a';\nimport C from './c';\nexport { B as Best };\nexport default C;\n";
        let on: Vec<(String, Taken)> = script(text)
            .into_iter()
            .filter(|i| i.passes_on)
            .map(|i| (i.from, i.taken))
            .collect();
        assert_eq!(
            on,
            [
                ("./a".to_string(), names(&[("B", "Best")])),
                ("./c".to_string(), names(&[("default", "default")])),
            ]
        );
        let own = exports(b"export const a = 1;\nexport default function Page() {}\nexport async function go() {}\nexport { x as y };\n");
        let own = own.expect("told");
        assert_eq!(own.len(), 4, "{own:?}");
        assert!(["a", "default", "go", "y"].iter().all(|n| own.contains(*n)));
        assert_eq!(
            exports(b"export const { a } = b;\nexport const c = 1;"),
            None
        );
    }

    #[test]
    fn a_module_name_means_a_file_of_the_project() {
        let dir = tempfile::tempdir().expect("folder");
        let write = |file: &str, text: &str| {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, text).expect("written");
        };
        write(
            "app/tsconfig.json",
            "{ // ours\n \"compilerOptions\": { \"baseUrl\": \".\", /* all */ \"paths\": { \"@/*\": [\"src/*\",], \"~kit\": [\"src/kit/index\"] } } }",
        );
        write("kit/package.json", "{\"name\": \"@shop/kit\"}");
        let files: Vec<String> = [
            "app/tsconfig.json",
            "kit/package.json",
            "app/src/a/Dialog.tsx",
            "app/src/a/index.ts",
            "app/src/kit/index.ts",
            "app/src/data.json",
            "kit/src/button.tsx",
            "kit/src/index.ts",
        ]
        .map(String::from)
        .to_vec();
        let modules = Modules::of(&dir.path().display().to_string(), &files);
        let of = |file: &str, from: &str| {
            modules
                .script(file, from)
                .map(|i| files[i as usize].as_str())
        };
        let test = "app/src/b/x.test.tsx";
        for (from, want) in [
            ("../a/Dialog", "app/src/a/Dialog.tsx"),
            ("../a/Dialog.js", "app/src/a/Dialog.tsx"),
            ("../a", "app/src/a/index.ts"),
            ("../data.json?raw", "app/src/data.json"),
            ("@/a/Dialog", "app/src/a/Dialog.tsx"),
            ("~kit", "app/src/kit/index.ts"),
            ("src/a", "app/src/a/index.ts"),
            ("@shop/kit", "kit/src/index.ts"),
            ("@shop/kit/button", "kit/src/button.tsx"),
        ] {
            assert_eq!(of(test, from), Some(want), "{from}");
        }
        for from in [
            "react",
            "../../../../../etc/passwd",
            "@/none",
            "@shop/other",
        ] {
            assert_eq!(of(test, from), None, "{from}");
        }
        // The alias is that of the other package.
        assert_eq!(of("kit/src/button.tsx", "@/a/Dialog"), None);
    }
}
