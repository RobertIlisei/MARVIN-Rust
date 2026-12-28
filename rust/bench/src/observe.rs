//! What one run left behind, as named sections of lines, made comparable.
//! Ids, times, ports and the fixture's path are replaced; no other text is.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;

use regex::Regex;
use serde_json::{Value, json};

use crate::engine::{Fixture, environment};

#[derive(Default, Clone)]
pub struct Observation {
    pub sections: Vec<(String, Vec<String>)>,
}

impl Observation {
    pub fn push(&mut self, name: impl Into<String>, lines: Vec<String>) {
        self.sections.push((name.into(), lines));
    }
}

/// The first difference of two observations, readable.
pub fn compare(a: &Observation, b: &Observation) -> Option<String> {
    let names =
        |o: &Observation| -> Vec<String> { o.sections.iter().map(|s| s.0.clone()).collect() };
    for (name, left) in &a.sections {
        let Some((_, right)) = b.sections.iter().find(|s| &s.0 == name) else {
            return Some(format!("[{name}] only in the first run"));
        };
        let at = (0..left.len().max(right.len())).find(|&i| left.get(i) != right.get(i));
        if let Some(i) = at {
            return Some(difference(name, i, left.get(i), right.get(i)));
        }
    }
    let first = names(a);
    names(b)
        .into_iter()
        .find(|n| !first.contains(n))
        .map(|n| format!("[{n}] only in the second run"))
}

fn difference(name: &str, line: usize, a: Option<&String>, b: Option<&String>) -> String {
    let empty = String::from("(nothing)");
    let (a, b) = (a.unwrap_or(&empty), b.unwrap_or(&empty));
    let same = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let from = same.saturating_sub(60);
    let cut = |s: &str| -> String { s.chars().skip(from).take(200).collect() };
    format!(
        "[{name}] line {} differs at character {same}\n    first:  {}\n    second: {}",
        line + 1,
        cut(a),
        cut(b)
    )
}

/// Replaces what may differ between two runs, numbering ids by first sight.
pub struct Normaliser {
    paths: Vec<(String, &'static str)>,
    id: Regex,
    time: Regex,
    millis: Regex,
    fields: Regex,
    request: Regex,
    /// The rewind preview's token: a hash over ids and times.
    token: Regex,
    /// A process id inside a tool's answer ("Background job started (…, pid 1)").
    pid: Regex,
    ids: HashMap<String, usize>,
    requests: HashMap<String, usize>,
}

impl Normaliser {
    pub fn new(fixture: &Fixture, ports: &[u16]) -> Result<Self, String> {
        let regex = |r: &str| Regex::new(r).map_err(|e| e.to_string());
        let mut paths = vec![(fixture.root.join("run").display().to_string(), "$ROOT")];
        paths.push((fixture.root.display().to_string(), "$BENCH"));
        // The same path as a folder name, as session stores spell it.
        let squashed: String = paths[0]
            .0
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        paths.push((squashed, "$SQUASHED"));
        for port in ports {
            paths.push((format!("127.0.0.1:{port}"), "127.0.0.1:$PORT"));
            paths.push((format!("localhost:{port}"), "localhost:$PORT"));
            paths.push((format!("PORT={port}"), "PORT=$PORT"));
        }
        Ok(Self {
            paths,
            // The second kind is a short one with its store's letter (`n-…`).
            id: regex(
                r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\b[a-z]{1,4}-[0-9a-f]{12}\b|\brule-[0-9a-z]{8}-[0-9a-z]{5}\b",
            )?,
            time: regex(r"\d{4}-\d\d-\d\d[T ]\d\d[:-]\d\d[:-]\d\d([.-]\d+)?(Z|[+-]\d\d:\d\d)?")?,
            millis: regex(r"\b1[789]\d{11}\b")?,
            fields: regex(
                r#"("(?:durationMs|duration_ms|ageMs|elapsedMs|uptimeMin|pid|freeBytes|mtime|sinceMs)":)\s*[0-9.]+"#,
            )?,
            request: regex(r#""request_id":"([^"]+)""#)?,
            token: regex(r#"("token":)"[0-9a-f]{40}""#)?,
            pid: regex(r"\bpid \d+")?,
            ids: HashMap::new(),
            requests: HashMap::new(),
        })
    }

    pub fn line(&mut self, line: &str) -> String {
        let mut s = line.to_owned();
        for (from, to) in &self.paths {
            s = s.replace(from, to);
        }
        let ids = &mut self.ids;
        s = self
            .id
            .replace_all(&s, |c: &regex::Captures<'_>| {
                let next = ids.len() + 1;
                format!("<id{}>", ids.entry(c[0].to_owned()).or_insert(next))
            })
            .into_owned();
        let requests = &mut self.requests;
        s = self
            .request
            .replace_all(&s, |c: &regex::Captures<'_>| {
                // The stand-in's own are already the same in every run.
                if c[1].starts_with("req-") {
                    return c[0].to_owned();
                }
                let next = requests.len() + 1;
                format!(
                    r#""request_id":"<r{}>""#,
                    requests.entry(c[1].to_owned()).or_insert(next)
                )
            })
            .into_owned();
        s = self.time.replace_all(&s, "<time>").into_owned();
        s = self.pid.replace_all(&s, "pid <n>").into_owned();
        // A digest over the proposal and the time it was made, and a turn id
        // cut to eight digits in a resume note.
        for (before, length) in [("merge-auth:", 16), ("previous turn (", 8)] {
            if let Some(at) = s.find(before) {
                let start = at + before.len();
                if s.get(start..start + length).is_some() {
                    s.replace_range(start..start + length, "<cut>");
                }
            }
        }
        s = self.token.replace_all(&s, r#"$1"<token>""#).into_owned();
        s = self.millis.replace_all(&s, "<ms>").into_owned();
        self.fields.replace_all(&s, "${1}<n>").into_owned()
    }

    pub fn apply(&mut self, observation: &mut Observation) {
        for (name, lines) in &mut observation.sections {
            *name = self.line(name);
            for line in lines {
                *line = self.line(line);
            }
        }
        // Git lists refs by name, and some names hold ids: by number, then.
        for (name, lines) in &mut observation.sections {
            if name == "git refs" {
                lines.sort();
            }
        }
        // File sections are found by name, so their order does not matter.
        observation.sections.sort_by_key(|s| {
            let kind = ["stream", "http", "program", "git", "file"]
                .iter()
                .position(|k| s.0.starts_with(k));
            (kind, s.0.clone())
        });
    }
}

/// Variables that belong to how the bench starts an engine, not to the engine.
fn harness(name: &str) -> bool {
    // PWD and SHLVL come from the shell that starts a `--against` engine.
    ["PWD", "SHLVL"].contains(&name)
        || name.starts_with("NEXT_")
        || name.starts_with("__")
        || name.starts_with("FAKE_CLAUDE_")
        || ["TURBOPACK", "NODE_ENV", "HOSTNAME", "MARVIN_RUST_DATA_DIR"].contains(&name)
}

/// Sets aside what scouts and advisors were given to search with, which the
/// release compared against does not have (`known.json`, `agents`).
fn search_agents(line: &mut Value) {
    for name in ["scout", "advisor"] {
        // `get_mut`: indexing would add the keys to every other line.
        if let Some(agent) = line
            .get_mut("request")
            .and_then(|r| r.get_mut("agents"))
            .and_then(|a| a.get_mut(name))
            .and_then(Value::as_object_mut)
        {
            agent.shift_remove("tools");
            agent.insert("prompt".into(), "<prompt>".into());
        }
    }
}

/// One stand-in log: the conversation in order, and apart from it what the host
/// sends whenever it likes (context use, account, and the like).
pub fn program(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut ordered, mut loose) = (Vec::new(), Vec::new());
    let mut asked: Vec<Value> = Vec::new();
    let mut answers: Vec<(u64, String)> = Vec::new();
    // The host names its first request as it likes: by chance, or by counting
    // from the start of each program.
    let mut first_request = Value::Null;
    // The program runs from the bench's own folder, and an engine may put the
    // program's folder first on its path.
    let beside = std::env::current_exe()
        .ok()
        .and_then(|p| Some(format!("{}:", p.parent()?.display())))
        .unwrap_or_default();
    let flush = |answers: &mut Vec<(u64, String)>, ordered: &mut Vec<String>| {
        // Callbacks of one event run at once: their answers in request order,
        // after the last of their requests.
        answers.sort();
        ordered.extend(answers.drain(..).map(|a| a.1));
    };
    for entry in text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        let mut line = entry["line"].clone();
        if std::env::var_os("MARVIN_BENCH_SEARCH_AGENTS").is_some() {
            search_agents(&mut line);
        }
        let line = &line;
        match entry["ev"].as_str().unwrap_or_default() {
            "start" => {
                ordered.push(format!("argv {}", entry["argv"]));
                ordered.push(format!("cwd {}", entry["cwd"]));
                for (name, value) in entry["env"].as_object().into_iter().flatten() {
                    if !harness(name) {
                        let mut value = value.as_str().unwrap_or_default();
                        if name == "PATH" && !beside.is_empty() {
                            value = value.strip_prefix(&beside).unwrap_or(value);
                        }
                        ordered.push(format!("env {name}={value}"));
                    }
                }
            }
            "in" if line["type"] == "control_request" => {
                if line["request"]["subtype"] == "initialize" {
                    first_request = line["request_id"].clone();
                    ordered.push(
                        format!("in {line}").replace(&first_request.to_string(), "\"<init>\""),
                    );
                } else {
                    asked.push(line["request_id"].clone());
                    loose.push(format!("in {}", line["request"]));
                }
            }
            "in" if line["type"] == "control_response" => {
                let number = line["response"]["request_id"]
                    .as_str()
                    .and_then(|id| id.strip_prefix("req-"))
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
                answers.push((number, format!("in {line}")));
            }
            "out"
                if line["type"] == "control_response"
                    && asked.contains(&line["response"]["request_id"]) => {}
            kind => {
                if !(kind == "out" && line["request"]["subtype"] == "hook_callback") {
                    flush(&mut answers, &mut ordered);
                }
                let mut shown = entry.clone();
                if let Some(o) = shown.as_object_mut() {
                    o.remove("seq");
                    o.remove("ev");
                }
                let shown = if line.is_null() { shown } else { line.clone() };
                let mut shown = format!("{kind} {shown}");
                if shown.contains("control_response") && !first_request.is_null() {
                    shown = shown.replace(&first_request.to_string(), "\"<init>\"");
                }
                ordered.push(shown);
            }
        }
    }
    flush(&mut answers, &mut ordered);
    loose.sort();
    (ordered, loose)
}

fn shown(bytes: Vec<u8>) -> Vec<String> {
    match String::from_utf8(bytes) {
        Ok(text) => {
            let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
            if lines.last().is_some_and(String::is_empty) {
                lines.pop();
            } else {
                lines.push("(no newline at the end)".into());
            }
            lines
        }
        Err(e) => {
            // FNV-1a: enough to see that two binary files differ.
            let hash = e.as_bytes().iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
            });
            vec![format!("binary, {} bytes, {hash:016x}", e.as_bytes().len())]
        }
    }
}

/// Written by the engine from its own sources or state: names are compared.
const NAMES_ONLY: [&str; 5] = [
    "data/core-skills",
    "data/code-nav",
    "data/plugin-stage",
    // The engine's own heap and resident memory.
    "data/memory-state.json",
    // A fresh secret at every start.
    "data/supervisor/token",
];

fn walk(root: &Path, at: &Path, files: &mut BTreeMap<String, Vec<String>>) {
    let Ok(entries) = std::fs::read_dir(at) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .strip_prefix(root)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        // The Rust engine's claim on the data folder (RUST-011).
        if name == "data/engine.lock" {
            continue;
        }
        if name.ends_with("/.git") && path.is_dir() {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            let target = std::fs::read_link(&path).unwrap_or_default();
            files.insert(name, vec![format!("link to {}", target.display())]);
        } else if kind.is_dir() {
            walk(root, &path, files);
        } else if NAMES_ONLY.iter().any(|p| name.starts_with(p)) {
            files.insert(name, vec!["present".into()]);
        } else {
            files.insert(name, shown(std::fs::read(&path).unwrap_or_default()));
        }
    }
}

pub fn files(fixture: &Fixture, observation: &mut Observation) {
    let run = fixture.run();
    let mut found = BTreeMap::new();
    for folder in ["data", "proj", "home"] {
        walk(&run, &run.join(folder), &mut found);
    }
    for (name, lines) in found {
        observation.push(format!("file {name}"), lines);
    }
    let project = run.join("proj");
    if project.join(".git").is_dir() {
        let git = |args: &[&str]| -> Vec<String> {
            let out = Command::new("git")
                .arg("-C")
                .arg(&project)
                .args(args)
                .env_clear()
                .envs(environment(fixture))
                .output();
            out.map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
        };
        observation.push(
            "git refs",
            git(&["for-each-ref", "--format=%(refname) %(tree) %(subject)"]),
        );
        observation.push("git worktrees", git(&["worktree", "list", "--porcelain"]));
        observation.push(
            "git status",
            git(&["status", "--porcelain", "--untracked-files=all"]),
        );
        observation.push(
            "git exclude",
            shown(std::fs::read(project.join(".git/info/exclude")).unwrap_or_default()),
        );
    }
}

/// A server-sent event as one line.
pub fn event(name: &str, data: &str) -> String {
    let data: Value = serde_json::from_str(data).unwrap_or_else(|_| json!(data));
    format!("{name} {data}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalised(lines: &[&str]) -> Vec<String> {
        let normaliser = Fixture::new().and_then(|f| Normaliser::new(&f, &[40001]));
        let mut normaliser = match normaliser {
            Ok(n) => n,
            Err(why) => return vec![why],
        };
        lines.iter().map(|l| normaliser.line(l)).collect()
    }

    #[test]
    fn ids_and_times_are_replaced_and_texts_are_not() {
        let out = normalised(&[
            r#"{"id":"11111111-2222-4333-8444-555555555555","at":"2026-12-27T07:20:58.347Z","durationMs":5,"text":"5 ms, 127.0.0.1:40001"}"#,
        ]);
        assert_eq!(
            out,
            [r#"{"id":"<id1>","at":"<time>","durationMs":<n>,"text":"5 ms, 127.0.0.1:$PORT"}"#]
        );
    }

    #[test]
    fn answers_to_callbacks_that_run_at_once_may_come_in_any_order() {
        let ask = |n: u8, what: &str| {
            format!(
                r#"{{"ev":"out","line":{{"type":"control_request","request_id":"req-{n}","request":{{"subtype":"{what}"}}}}}}"#
            )
        };
        let answer = |n: u8, said: &str| {
            format!(
                r#"{{"ev":"in","line":{{"type":"control_response","response":{{"request_id":"req-{n}","response":"{said}"}}}}}}"#
            )
        };
        let read = |lines: &[String]| program(&lines.join("\n")).0;
        let hook = "hook_callback";
        let at_once = [ask(1, hook), ask(2, hook), answer(1, "a"), answer(2, "b")];
        let between = [ask(1, hook), answer(1, "a"), ask(2, hook), answer(2, "b")];
        let swapped = [ask(1, hook), ask(2, hook), answer(2, "b"), answer(1, "a")];
        assert_eq!(read(&at_once), read(&between));
        assert_eq!(read(&at_once), read(&swapped));
        let other = [ask(1, hook), ask(2, hook), answer(1, "b"), answer(2, "a")];
        assert_ne!(read(&at_once), read(&other));
        let waited = [ask(1, hook), answer(1, "a"), ask(2, "can_use_tool")];
        let late = [ask(1, hook), ask(2, "can_use_tool"), answer(1, "a")];
        assert_ne!(read(&waited), read(&late));
    }

    #[test]
    fn the_first_difference_is_named() {
        let mut a = Observation::default();
        a.push("stream s1", vec!["one".into(), "two".into()]);
        let mut b = Observation::default();
        b.push("stream s1", vec!["one".into(), "tow".into()]);
        assert!(compare(&a, &a).is_none());
        assert!(compare(&a, &b).is_some_and(|d| d.contains("[stream s1] line 2")));
    }
}
