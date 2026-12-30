//! What an update would change: the files, their text, and the parts that
//! deserve a look because they run, reach out or widen what is allowed.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use super::tree::{Leaf, Tree};
use crate::{Ctx, git, read_json};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Changed {
    pub path: String,
    /// `added`, `changed` or `removed`.
    pub change: &'static str,
}

/// One reason to look before saying yes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Point {
    /// `script`, `program`, `mcp`, `hook`, `command`, `agent`, `tools`,
    /// `address`, `settings`, `link`, `hidden` or `long`.
    pub kind: &'static str,
    pub path: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Text {
    pub path: String,
    pub text: String,
    pub added: usize,
    pub removed: usize,
    /// Not all of it is here.
    pub cut: bool,
}

/// A text file beyond this is not compared as text.
const TEXT_FILE: u64 = 256 * 1024;
const TEXTS: usize = 80;
const TEXT_EACH: usize = 60_000;
const TEXT_ALL: usize = 400_000;
/// A line nobody reads to its end in a window.
const LONG_LINE: usize = 2_000;
const SHOWN: usize = 200;

pub fn changed(old: &Tree, new: &Tree) -> Vec<Changed> {
    let paths: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let change = match (old.get(path), new.get(path)) {
                (None, _) => "added",
                (_, None) => "removed",
                (Some(a), Some(b)) if a != b => "changed",
                _ => return None,
            };
            Some(Changed {
                path: path.clone(),
                change,
            })
        })
        .collect()
}

const SCRIPTS: [&str; 33] = [
    "sh",
    "bash",
    "zsh",
    "fish",
    "ksh",
    "py",
    "pyw",
    "rb",
    "pl",
    "php",
    "lua",
    "js",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "mts",
    "cts",
    "tsx",
    "ps1",
    "bat",
    "cmd",
    "command",
    "applescript",
    "scpt",
    "awk",
    "tcl",
    "r",
    "jl",
    "swift",
    "go",
    "rs",
    "java",
];
/// Files that are not text and start nothing.
const MEDIA: [&str; 24] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "bmp", "tif", "tiff", "avif", "heic", "pdf",
    "ttf", "otf", "woff", "woff2", "mp3", "wav", "ogg", "mp4", "mov", "webm", "icns",
];

fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_lowercase(),
        _ => String::new(),
    }
}

/// The file as text; nothing for one that is not, or is too large.
fn text_of(root: &Path, path: &str, tree: &Tree) -> Option<String> {
    match tree.get(path)? {
        Leaf::File { size, .. } if *size <= TEXT_FILE => {
            let bytes = fs::read(root.join(path)).ok()?;
            (!bytes.contains(&0))
                .then(|| String::from_utf8(bytes).ok())
                .flatten()
        }
        _ => None,
    }
}

fn starts_with_shebang(root: &Path, path: &str) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 2];
    fs::File::open(root.join(path)).is_ok_and(|mut f| f.read_exact(&mut head).is_ok())
        && head == *b"#!"
}

/// Never fails to compile: each pattern is a literal, used by the tests.
fn pattern(text: &str) -> Regex {
    #[allow(clippy::expect_used)]
    Regex::new(text).expect("pattern")
}

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)\b((?:https?|wss?|ftps?|ssh|git|sftp)://[^\s<>"'`)\]}|\\]+|git@[a-z0-9.-]+:[^\s<>"'`)\]}|\\]+)"#,
    )
});
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(?:\d{1,3}\.){3}\d{1,3}(?::\d{1,5})?\b"));
static HEADER_KEY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([A-Za-z][A-Za-z0-9_-]*)\s*:(.*)$"));

/// The host and the first part of the path: who is reached, not which page.
fn address_of(url: &str) -> String {
    let url = url.trim_end_matches(['.', ',', ';', ':', '*', '_']);
    if let Some(rest) = url.to_lowercase().strip_prefix("git@") {
        return rest.split('/').next().unwrap_or(rest).to_string();
    }
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let mut parts = rest[..end].split('/').filter(|p| !p.is_empty());
    let host = parts.next().unwrap_or_default().to_lowercase();
    match parts.next() {
        Some(first) => format!("{host}/{first}"),
        None => host,
    }
}

fn addresses(text: &str) -> BTreeSet<String> {
    let urls = ADDRESS.find_iter(text).map(|m| address_of(m.as_str()));
    let numbers = NUMBER.find_iter(text).map(|m| m.as_str().to_string());
    urls.chain(numbers).filter(|a| !a.is_empty()).collect()
}

/// Characters that are there and are not seen, or that turn a line around.
fn hidden(c: char) -> bool {
    matches!(
        c,
        '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
            | '\u{00ad}'
            | '\u{e0000}'..='\u{e007f}'
    ) || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

/// The keys of a header block and their values, continuation lines joined.
fn header(text: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let text = text.replace("\r\n", "\n");
    let Some(rest) = text.strip_prefix("---\n") else {
        return out;
    };
    let mut key = String::new();
    for line in rest.split('\n').take_while(|l| !l.starts_with("---")) {
        if let Some(m) = HEADER_KEY.captures(line) {
            key = m[1].to_string();
            out.insert(key.clone(), m[2].trim().into());
        } else if let Some(Value::String(value)) = out.get_mut(&key) {
            value.push('\n');
            value.push_str(line.trim().trim_start_matches("- "));
        }
    }
    out
}

/// The entries of a tool list, however it is written.
fn tools(value: Option<&Value>) -> BTreeSet<String> {
    let text = value.and_then(Value::as_str).unwrap_or_default();
    let (mut out, mut one, mut depth) = (BTreeSet::new(), String::new(), 0usize);
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && (c.is_whitespace() || matches!(c, ',' | '[' | ']' | '"' | '\'')) {
            out.insert(std::mem::take(&mut one));
        } else {
            one.push(c);
        }
    }
    out.insert(one);
    out.remove("");
    out
}

fn clip(text: &str) -> String {
    let mut out: String = text.chars().filter(|c| !hidden(*c)).take(SHOWN).collect();
    if text.chars().count() > SHOWN {
        out.push('…');
    }
    out
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    clip(&items.into_iter().collect::<Vec<_>>().join(", "))
}

struct Sides<'a> {
    old_root: &'a Path,
    old: &'a Tree,
    new_root: &'a Path,
    new: &'a Tree,
}

impl Sides<'_> {
    fn texts(&self, path: &str) -> (Option<String>, Option<String>) {
        (
            text_of(self.old_root, path, self.old),
            text_of(self.new_root, path, self.new),
        )
    }

    /// The parts of a `SKILL.md`, a command or an agent that set rights.
    fn header_points(&self, path: &str, out: &mut Vec<Point>) {
        let (old, new) = self.texts(path);
        let Some(new) = new else { return };
        let (was, now) = (header(old.as_deref().unwrap_or_default()), header(&new));
        let known = old.is_some();
        let mut say = |kind, detail: String| {
            out.push(Point {
                kind,
                path: path.to_string(),
                detail,
            });
        };
        for key in ["allowed-tools", "allowedTools", "tools"] {
            let (a, b) = (tools(was.get(key)), tools(now.get(key)));
            let more: Vec<String> = b.difference(&a).cloned().collect();
            if !more.is_empty() {
                say("tools", format!("{key}: {}", list(more)));
            } else if known && !a.is_empty() && b.is_empty() {
                say("tools", format!("{key} is gone: every tool"));
            }
        }
        for key in ["disallowed-tools", "disallowedTools"] {
            let fewer: Vec<String> = tools(was.get(key))
                .difference(&tools(now.get(key)))
                .cloned()
                .collect();
            if !fewer.is_empty() {
                say("tools", format!("no longer kept out: {}", list(fewer)));
            }
        }
        for (key, kind) in [
            ("permissionMode", "tools"),
            ("hooks", "hook"),
            ("mcpServers", "mcp"),
        ] {
            if now.get(key).is_some() && now.get(key) != was.get(key) {
                let value = now.get(key).and_then(Value::as_str).unwrap_or_default();
                say(kind, format!("{key}: {}", clip(&value.replace('\n', " "))));
            }
        }
    }

    /// The manifest's own declarations, key by key.
    fn manifest_points(&self, path: &str, out: &mut Vec<Point>) {
        const PLAIN: [&str; 10] = [
            "name",
            "displayName",
            "version",
            "description",
            "author",
            "homepage",
            "repository",
            "license",
            "keywords",
            "category",
        ];
        let read = |root: &Path| match read_json(&root.join(path)) {
            Some(Value::Object(map)) => map,
            _ => Map::new(),
        };
        let (was, now) = (read(self.old_root), read(self.new_root));
        for (key, value) in &now {
            if PLAIN.contains(&key.as_str()) || was.get(key) == Some(value) {
                continue;
            }
            let kind = match key.as_str() {
                "mcpServers" => "mcp",
                "hooks" => "hook",
                "commands" => "command",
                "agents" => "agent",
                _ => "settings",
            };
            out.push(Point {
                kind,
                path: path.to_string(),
                detail: clip(&format!("{key}: {value}")),
            });
        }
    }
}

/// What kind of part a plugin's path belongs to.
fn part_of(path: &str) -> Option<&'static str> {
    let first = path.split('/').next().unwrap_or_default();
    let file = path.rsplit('/').next().unwrap_or_default();
    match (first, file) {
        ("hooks", _) => Some("hook"),
        ("commands", _) => Some("command"),
        ("agents", _) => Some("agent"),
        (_, ".mcp.json") => Some("mcp"),
        ("settings.json" | ".lsp.json" | "monitors" | "output-styles" | "bin", _) => {
            Some("settings")
        }
        _ => None,
    }
}

/// Everything in the new version that deserves a look, against the old one.
pub fn points(old_root: &Path, old: &Tree, new_root: &Path, new: &Tree) -> Vec<Point> {
    let sides = Sides {
        old_root,
        old,
        new_root,
        new,
    };
    let mut out = Vec::new();
    let mut known = BTreeSet::new();
    for path in old.keys() {
        known.extend(addresses(&text_of(old_root, path, old).unwrap_or_default()));
    }
    let mut fresh = BTreeSet::new();
    for Changed { path, change } in changed(old, new) {
        if change == "removed" {
            continue;
        }
        let mut say = |kind, detail: &str| {
            out.push(Point {
                kind,
                path: path.clone(),
                detail: detail.to_string(),
            });
        };
        let (runs, size) = match &new[&path] {
            Leaf::Link(to) => {
                say("link", &clip(&format!("{change}: a link to {to}")));
                continue;
            }
            Leaf::File { runs, size, .. } => (*runs, *size),
        };
        if let Some(kind) = part_of(&path) {
            say(kind, change);
        }
        let ext = extension(&path);
        let text = text_of(new_root, &path, new);
        if runs || SCRIPTS.contains(&ext.as_str()) || starts_with_shebang(new_root, &path) {
            say("script", change);
        } else if text.is_none() && !MEDIA.contains(&ext.as_str()) {
            if size > TEXT_FILE {
                say("long", "too large to show");
            } else {
                say("program", "it is not text");
            }
        }
        let Some(text) = text else { continue };
        let before = text_of(old_root, &path, old).unwrap_or_default();
        let count = |t: &str| t.chars().skip(1).filter(|c| hidden(*c)).count();
        if count(&text) > count(&before) {
            say("hidden", "characters that cannot be seen");
        }
        let long = |t: &str| t.lines().filter(|l| l.chars().count() > LONG_LINE).count();
        if long(&text) > long(&before) {
            say("long", "a very long line");
        }
        fresh.extend(
            addresses(&text)
                .into_iter()
                .filter(|a| !known.contains(a))
                .map(|a| (a, path.clone())),
        );
        if ext == "md" {
            sides.header_points(&path, &mut out);
        }
        if path == ".claude-plugin/plugin.json" {
            sides.manifest_points(&path, &mut out);
        }
    }
    let mut named = BTreeSet::new();
    for (address, path) in fresh {
        if named.insert(address.clone()) {
            out.push(Point {
                kind: "address",
                path,
                detail: clip(&address),
            });
        }
    }
    out
}

/// The kinds alone, for a row.
pub fn kinds(points: &[Point]) -> Vec<String> {
    let kinds: BTreeSet<&str> = points.iter().map(|p| p.kind).collect();
    kinds.into_iter().map(str::to_string).collect()
}

/// The instructions first, then what else the assistant reads, then the rest.
fn order(path: &str) -> (u8, &str) {
    let rank = match (path.rsplit('/').next(), extension(path).as_str()) {
        (Some("SKILL.md"), _) => 0,
        (_, "md") => 1,
        (_, "json") => 2,
        _ => 3,
    };
    (rank, path)
}

/// The text of every changed file, as far as there is room. The paths of what
/// did not fit come back as points: unread text is a reason to look.
pub fn texts(
    ctx: &Ctx,
    old_root: &Path,
    old: &Tree,
    new_root: &Path,
    new: &Tree,
) -> (Vec<Text>, Vec<Point>) {
    let mut paths = changed(old, new);
    paths.sort_by(|a, b| order(&a.path).cmp(&order(&b.path)));
    let (mut out, mut unread, mut room) = (Vec::new(), Vec::new(), TEXT_ALL);
    for Changed { path, change } in paths {
        let is_text = |root: &Path, tree: &Tree| {
            !tree.contains_key(&path) || text_of(root, &path, tree).is_some()
        };
        if !is_text(old_root, old) || !is_text(new_root, new) {
            continue;
        }
        let name = |root: &Path, tree: &Tree| {
            if tree.contains_key(&path) {
                crate::show(&root.join(&path))
            } else {
                "/dev/null".to_string()
            }
        };
        let mut cut = true;
        if out.len() < TEXTS && room > 0 {
            let whole = git::difference(
                ctx,
                Path::new("/"),
                &name(old_root, old),
                &name(new_root, new),
            );
            let failed = whole.is_none();
            let whole = whole.unwrap_or_default();
            // From the first change on: the lines above name MARVIN's folders.
            let body: Vec<&str> = whole.lines().skip_while(|l| !l.starts_with("@@")).collect();
            let count = |sign: char| body.iter().filter(|l| l.starts_with(sign)).count();
            let (added, removed) = (count('+'), count('-'));
            let whole = body.join("\n");
            let most = TEXT_EACH.min(room);
            let text: String = whole.chars().take(most).collect();
            cut = failed || text.len() < whole.len();
            room = room.saturating_sub(text.len());
            out.push(Text {
                path: path.clone(),
                text,
                added,
                removed,
                cut,
            });
        }
        if cut && change != "removed" {
            unread.push(Point {
                kind: "long",
                path,
                detail: "not all of the text is shown".into(),
            });
        }
    }
    (out, unread)
}
