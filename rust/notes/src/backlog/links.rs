//! `note-links.ts`: the derived `**Related:**` trailer of a backlog note.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js};
use regex::Regex;

use super::similarity::extract_path_refs;

pub const LINK_MARKER: &str = "<!-- marvin:links -->";

const ADR_DIRS: [&str; 2] = ["docs/adr", "docs/decisions"];

/// Without the newlines and spaces that may follow the marker, and without the
/// one generated `**Related:**` line.
fn after_marker(rest: &str) -> &str {
    let rest = rest.trim_start_matches(|c| c != '\n' && js::is_ws(c));
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    match rest.strip_prefix("**Related:**") {
        Some(line) => match line.find('\n') {
            Some(end) => &line[end + 1..],
            None => "",
        },
        None => rest,
    }
}

/// Removes the generated blocks and keeps whatever was written after them.
/// (The original recurses; a loop cannot run out of stack.)
pub fn strip_link_trailer(body: &str) -> String {
    let mut before = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find(LINK_MARKER) {
        before.push(js::trim_end(&rest[..at]));
        rest = after_marker(&rest[at + LINK_MARKER.len()..]);
    }
    let mut out = rest.to_string();
    for head in before.iter().rev() {
        let stranded = js::trim(&out);
        out = if stranded.is_empty() {
            (*head).to_string()
        } else {
            format!("{head}\n\n{stranded}")
        };
    }
    out
}

/// ADR number (no leading zeros) to the note's path without `.md`.
pub type AdrIndex = HashMap<String, String>;

static ADR_FILE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^([0-9]{3,4})[-_]").ok());
static ADR_REF: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?-u:\b)[Aa][Dd][Rr](?:-|{ws})?([0-9]{{2,4}})(?-u:\b)",
        ws = js::WS
    ))
    .ok()
});

/// `String(Number(digits))` for a run of at most four digits.
fn without_leading_zeros(digits: &str) -> String {
    digits.parse::<u32>().unwrap_or(0).to_string()
}

pub fn build_adr_index(work_dir: &Path) -> AdrIndex {
    let mut index = AdrIndex::new();
    for dir in ADR_DIRS {
        let Ok(names) = fsx::read_dir_names(&work_dir.join(dir)) else {
            continue;
        };
        for name in names {
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            let number = ADR_FILE.as_ref().and_then(|re| re.captures(&name));
            if let Some(number) = number.and_then(|c| c.get(1)) {
                index.insert(
                    without_leading_zeros(number.as_str()),
                    format!("{dir}/{stem}"),
                );
            }
        }
    }
    index
}

pub fn derive_links(
    text: &str,
    adr_index: &AdrIndex,
    file_exists: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut links = Vec::new();
    // Deduped on the note the link resolves to, with any `.md` stripped.
    let mut seen: HashSet<String> = HashSet::new();
    let key = |target: &str| target.strip_suffix(".md").unwrap_or(target).to_string();

    for m in ADR_REF.iter().flat_map(|re| re.captures_iter(text)) {
        let Some(digits) = m.get(1).map(|d| d.as_str()) else {
            continue;
        };
        // Unresolvable: omitted rather than a dead end.
        let Some(path) = adr_index.get(&without_leading_zeros(digits)) else {
            continue;
        };
        if seen.insert(key(path)) {
            links.push(format!("[[{path}|ADR-{digits}]]"));
        }
    }

    // Only paths that carry a folder, and only ones that exist.
    for r in extract_path_refs(text) {
        if !r.contains('/') || seen.contains(&key(&r)) || !file_exists(&r) {
            continue;
        }
        seen.insert(key(&r));
        links.push(format!("[[{r}]]"));
    }
    links
}

pub fn render_link_trailer(links: &[String]) -> String {
    if links.is_empty() {
        return String::new();
    }
    format!(
        "\n\n{LINK_MARKER}\n**Related:** {}\n",
        links.join(" \u{b7} ")
    )
}

/// `path.join(workDir, rel)`: an absolute `rel` stays inside `workDir`.
pub(crate) fn join(work_dir: &Path, rel: &str) -> std::path::PathBuf {
    marvin_base::paths::resolve(&work_dir.join(rel.trim_start_matches('/')))
}

pub fn link_trailer_for(text: &str, work_dir: &Path, adr_index: &AdrIndex) -> String {
    render_link_trailer(&derive_links(text, adr_index, |rel| {
        join(work_dir, rel).exists()
    }))
}
