//! What an update would change: the files, their text, and the parts that
//! deserve a look because they run, reach out or widen what is allowed.

use std::collections::{BTreeMap, BTreeSet};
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

/// Counted up whenever [`points`] says other things than before, so that what
/// was found by the old rules is found again.
pub const RULES: u32 = 1;

/// One reason to look before saying yes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Point {
    /// `script`, `program`, `mcp`, `hook`, `command`, `agent`, `tools`,
    /// `address`, `settings`, `link`, `hidden` or `long`.
    pub kind: &'static str,
    pub path: String,
    pub detail: String,
    /// Of an `address`: who is reached.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub site: Option<Site>,
}

/// The new addresses of one site.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Site {
    pub site: String,
    /// How many different links go there.
    pub count: usize,
    /// The version here names the site already, with other addresses.
    pub known: bool,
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

/// What ends a sentence and not a link.
const ENDS: [char; 6] = ['.', ',', ';', ':', '*', '_'];

/// The host and the first part of the path: who is reached, not which page.
fn address_of(url: &str) -> String {
    let url = url.trim_end_matches(ENDS);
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

/// Names of XML vocabularies, as their standards spell them. They look like
/// links and nobody follows them. One that is not here is an address.
const VOCABULARIES: [&str; 8] = [
    "http://ns.adobe.com/",
    "http://purl.oclc.org/ooxml/",
    "http://purl.org/dc/",
    "http://schemas.microsoft.com/office/",
    "http://schemas.openxmlformats.org/",
    "http://schemas.xmlsoap.org/",
    "http://www.inkscape.org/namespaces/",
    "http://www.sitemaps.org/schemas/",
];
static W3: LazyLock<Regex> = LazyLock::new(|| pattern(r"^http://www\.w3\.org/(?:XML|[12]\d{3})/"));

fn is_vocabulary(url: &str) -> bool {
    VOCABULARIES.iter().any(|v| url.starts_with(v)) || W3.is_match(url)
}

/// Where the well-known licence texts point: a host and how the path starts.
const LICENCE_LINKS: [(&str, &str); 14] = [
    ("apache.org", "licenses"),
    ("boost.org", "license_1_0"),
    ("creativecommons.org", "licenses"),
    ("creativecommons.org", "publicdomain"),
    ("fsf.org", ""),
    ("gnu.org", "licenses"),
    ("gnu.org", "philosophy"),
    ("mozilla.org", "mpl"),
    ("openfontlicense.org", ""),
    ("opensource.org", "license"),
    ("opensource.org", "licenses"),
    ("scripts.sil.org", "ofl"),
    ("spdx.org", "licenses"),
    ("unlicense.org", ""),
];

fn is_licence_link(url: &str) -> bool {
    let url = url.trim_end_matches(ENDS).to_lowercase();
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.strip_prefix("www.").unwrap_or(host);
    LICENCE_LINKS.iter().any(|(site, start)| {
        let after = path.strip_prefix(start);
        host == *site
            && after.is_some_and(|a| {
                start.is_empty() || !a.starts_with(|c: char| c.is_ascii_alphanumeric())
            })
    })
}

/// A file that by its name holds a licence.
fn is_licence(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = match extension(path).as_str() {
        "" => name,
        "txt" | "md" => name.rsplit_once('.').map_or(name, |(stem, _)| stem),
        _ => return false,
    };
    let plain = stem.to_lowercase();
    ["license", "licence", "copying", "notice", "ofl"].contains(&plain.as_str())
        || ["LICENSE-", "LICENCE-"].iter().any(|p| stem.starts_with(p))
        || stem.ends_with("-OFL")
}

/// The addresses of a file and the links that go to each.
fn addresses(path: &str, text: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let licence = is_licence(path);
    let urls = ADDRESS.find_iter(text).map(|m| m.as_str());
    let urls = urls.filter(|u| !is_vocabulary(u) && !(licence && is_licence_link(u)));
    let numbers = NUMBER.find_iter(text).map(|m| m.as_str());
    let all = urls
        .map(|u| (address_of(u), u))
        .chain(numbers.map(|n| (n.to_string(), n)));
    for (address, link) in all.filter(|(a, _)| !a.is_empty()) {
        let link = link.trim_end_matches(ENDS).to_string();
        out.entry(address).or_default().insert(link);
    }
    out
}

/// Who answers at an address, without a name and a password before it.
fn site_of(address: &str) -> String {
    let host = address.split('/').next().unwrap_or(address);
    let host = host.rsplit('@').next().unwrap_or(host);
    host.split(':').next().unwrap_or(host).to_string()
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
                site: None,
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
                site: None,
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
        let text = text_of(old_root, path, old).unwrap_or_default();
        known.extend(addresses(path, &text).into_keys());
    }
    let mut fresh: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
    for Changed { path, change } in changed(old, new) {
        if change == "removed" {
            continue;
        }
        let mut say = |kind, detail: &str| {
            out.push(Point {
                kind,
                path: path.clone(),
                detail: detail.to_string(),
                site: None,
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
        for (address, links) in addresses(&path, &text) {
            if !known.contains(&address) {
                let first = || (path.clone(), BTreeSet::new());
                fresh.entry(address).or_insert_with(first).1.extend(links);
            }
        }
        if ext == "md" {
            sides.header_points(&path, &mut out);
        }
        if path == ".claude-plugin/plugin.json" {
            sides.manifest_points(&path, &mut out);
        }
    }
    out.extend(sites(fresh, &known));
    out
}

/// One point for each site, with everything new that goes there.
fn sites(
    fresh: BTreeMap<String, (String, BTreeSet<String>)>,
    known: &BTreeSet<String>,
) -> Vec<Point> {
    let known: BTreeSet<String> = known.iter().map(|a| site_of(a)).collect();
    let mut by_site: BTreeMap<String, (String, Vec<String>, usize)> = BTreeMap::new();
    for (address, (path, links)) in fresh {
        let first = || (path, Vec::new(), 0);
        let (_, all, count) = by_site.entry(site_of(&address)).or_insert_with(first);
        all.push(address);
        *count += links.len();
    }
    let point = |(site, (path, all, count)): (String, (String, Vec<String>, usize))| Point {
        kind: "address",
        path,
        detail: list(all),
        site: Some(Site {
            known: known.contains(&site),
            site: clip(&site),
            count,
        }),
    };
    by_site.into_iter().map(point).collect()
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
                site: None,
            });
        }
    }
    (out, unread)
}
