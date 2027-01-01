//! The headings of a Markdown file and the text under one of them, read from
//! the file as it is now: the graph can be older than the document.

use std::path::Path;

use crate::text::{self, Place};

/// Of one answer, in bytes; the rest is named with its lines.
const SHOWN: usize = 24_000;

/// Whether the file is one whose headings are read here.
pub fn is_document(file: &str) -> bool {
    let ending = file.rsplit_once('.').map_or("", |(_, e)| e);
    ["md", "mdx", "markdown"].contains(&ending.to_ascii_lowercase().as_str())
}

fn read(root: &str, file: &str) -> Result<String, String> {
    let none = || format!("No file {file} in this project.");
    let root = std::fs::canonicalize(root).map_err(|_| none())?;
    let asked = Path::new(file);
    // A path out of the project is refused like a link that leads there.
    let inside = match asked.strip_prefix(&root) {
        Ok(rest) => rest,
        Err(_) if asked.is_absolute() => return Err(none()),
        Err(_) => asked,
    };
    match text::place(&root, &inside.to_string_lossy()) {
        Place::Here(_, meta) if meta.is_file() && meta.len() > text::MAX_BYTES => {
            Err(format!("{file} is over 2 MB."))
        }
        Place::Here(path, meta) if meta.is_file() => std::fs::read(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .map_err(|_| format!("{file} cannot be read.")),
        _ => Err(none()),
    }
}

fn size(lines: &[&str], section: &Section) -> usize {
    let held = &lines[section.from - 1..section.to];
    held.iter().map(|l| l.chars().count() + 1).sum()
}

fn rows<'a>(lines: &[&str], sections: impl Iterator<Item = &'a Section>) -> Vec<String> {
    sections
        .map(|s| {
            format!(
                "L{}-{} {} {} ({} chars)",
                s.from,
                s.to,
                "#".repeat(s.level),
                s.title,
                size(lines, s)
            )
        })
        .collect()
}

/// The headings of a document, as it is now.
pub fn headings(root: &str, file: &str, limit: usize) -> Result<String, String> {
    let text = read(root, file)?;
    let lines: Vec<&str> = text.lines().collect();
    let sections = outline(&text);
    if sections.is_empty() {
        return Ok(format!("{file}: {} lines, no headings.", lines.len()));
    }
    // Whole levels are left out before single headings are.
    let deepest = (1..=6)
        .rev()
        .find(|level| sections.iter().filter(|s| s.level <= *level).count() <= limit);
    let level = deepest.unwrap_or(1);
    let fits: Vec<&Section> = sections.iter().filter(|s| s.level <= level).collect();
    let (fits, level) = if fits.is_empty() {
        (sections.iter().collect(), 6)
    } else {
        (fits, level)
    };
    let mut out = vec![format!(
        "{file}: {} lines, {} characters, {} heading(s):",
        lines.len(),
        text.chars().count(),
        sections.len()
    )];
    out.extend(rows(&lines, fits.iter().take(limit).copied()));
    let left = sections.len() - fits.len().min(limit);
    if left > 0 {
        let deeper = if level < 6 && fits.len() <= limit {
            format!(", all deeper than level {level}")
        } else {
            String::new()
        };
        out.push(format!("… {left} more{deeper}: raise `limit`"));
    }
    Ok(out.join("\n"))
}

/// The text under one heading, or around one line, as it is now.
pub fn section(root: &str, file: &str, what: &str) -> Result<String, String> {
    let text = read(root, file)?;
    let lines: Vec<&str> = text.lines().collect();
    let sections = outline(&text);
    let found = find(&sections, what);
    let one = match found.as_slice() {
        [] => {
            return Err(format!(
                "No heading or line '{what}' in {file}. graph_lookup kind 'outline' lists its {} heading(s).",
                sections.len()
            ));
        }
        [one] => *one,
        many => {
            let mut out = vec![format!(
                "{} headings of {file} fit '{what}'. Ask again with the line of one:",
                many.len()
            )];
            out.extend(rows(&lines, many.iter().take(40).copied()));
            if many.len() > 40 {
                out.push(format!("… {} more", many.len() - 40));
            }
            return Ok(out.join("\n"));
        }
    };
    let mut out = format!("{file}:L{}-{}\n", one.from, one.to);
    for (i, line) in lines[one.from - 1..one.to].iter().enumerate() {
        if out.len() + line.len() > SHOWN {
            let at = one.from + i;
            out.push_str(&format!(
                "… cut: lines {at} to {} are not shown. Ask for a heading inside it, or read that range.",
                one.to
            ));
            return Ok(out);
        }
        out.push_str(line);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    Ok(out)
}

/// One heading and what stands under it, up to the next one of its level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub level: usize,
    pub title: String,
    /// Lines, counted from 1; both belong to it.
    pub from: usize,
    pub to: usize,
}

/// The mark that opens a code block: its byte and how many.
fn fence(line: &str) -> Option<(u8, usize)> {
    let mark = *line
        .as_bytes()
        .first()
        .filter(|b| matches!(b, b'`' | b'~'))?;
    let n = line.bytes().take_while(|b| *b == mark).count();
    // "```a```" on one line is text.
    (n >= 3 && !(mark == b'`' && line[n..].contains('`'))).then_some((mark, n))
}

/// Up to three spaces before a mark change nothing, more make it code.
fn unindented(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    (line.len() - rest.len() <= 3 && !rest.starts_with('\t')).then_some(rest)
}

/// `## Title ##` → 2 and `Title`.
fn marked(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let rest = &line[level.min(line.len())..];
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let title = rest.trim();
    let bare = title.trim_end_matches('#');
    let title = if bare.is_empty() || bare.ends_with([' ', '\t']) {
        bare.trim_end()
    } else {
        title
    };
    Some((level, title.to_string()))
}

/// The headings in the order of the file.
pub fn outline(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    let mut open: Option<(u8, usize)> = None;
    let mut comment = false;
    let mut before = "";
    let mut lines = 0;
    let mut front = false;
    for (i, line) in text.lines().enumerate() {
        lines = i + 1;
        // The fields before a document are no part of its text.
        if i == 0 && line.trim_end() == "---" {
            front = true;
            continue;
        }
        if front {
            front = !matches!(line.trim_end(), "---" | "...");
            continue;
        }
        let last = std::mem::take(&mut before);
        if comment {
            comment = !line.contains("-->");
            continue;
        }
        let Some(rest) = unindented(line) else {
            continue;
        };
        if let Some((mark, n)) = open {
            let same = rest.bytes().take_while(|b| *b == mark).count();
            if same >= n && rest[same..].trim().is_empty() {
                open = None;
            }
            continue;
        }
        if let Some(mark) = fence(rest) {
            open = Some(mark);
            continue;
        }
        if rest.starts_with("<!--") && !rest.contains("-->") {
            comment = true;
            continue;
        }
        let under = rest.trim_end();
        let found = if let Some((level, title)) = marked(rest) {
            Some((level, title, lines))
        } else if !last.is_empty()
            && !under.is_empty()
            && (under.bytes().all(|b| b == b'=') || under.bytes().all(|b| b == b'-'))
        {
            let level = if under.starts_with('=') { 1 } else { 2 };
            Some((level, last.trim().to_string(), lines - 1))
        } else {
            // A list, a quote and a table are no title over a line of dashes.
            if !under.is_empty() && !rest.starts_with(['-', '*', '+', '>', '|']) {
                before = line;
            }
            None
        };
        if let Some((level, title, from)) = found {
            out.push(Section {
                level,
                title,
                from,
                to: 0,
            });
        }
    }
    for i in 0..out.len() {
        let next = out[i + 1..].iter().find(|s| s.level <= out[i].level);
        out[i].to = next.map_or(lines, |s| s.from - 1);
    }
    out
}

/// A heading as it is compared: words, without marks of emphasis, code and
/// links, and without its number of spaces.
fn plain(title: &str) -> String {
    let words: String = title
        .chars()
        .filter(|c| !matches!(c, '`' | '*' | '#'))
        .collect();
    let words: Vec<&str> = words.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// The sections a heading or a line means: the whole title before a part of
/// one; of a line, the innermost section that holds it.
pub fn find<'a>(sections: &'a [Section], what: &str) -> Vec<&'a Section> {
    let line = what.trim().trim_start_matches(['L', 'l']).parse::<usize>();
    if let Ok(line) = line {
        let holds = |s: &&Section| (s.from..=s.to).contains(&line);
        return sections.iter().rev().find(holds).into_iter().collect();
    }
    let want = plain(what);
    let of = |fits: &dyn Fn(&str) -> bool| -> Vec<&Section> {
        sections.iter().filter(|s| fits(&plain(&s.title))).collect()
    };
    if want.is_empty() {
        return Vec::new();
    }
    let whole = of(&|t| t == want);
    if whole.is_empty() {
        of(&|t| t.contains(&want))
    } else {
        whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\ntitle: x\n---\n# Guide\n\nIntro\n\n## Set up\n\n```sh\n# not a heading\n~~~\n```\n\n### On a Mac ###\n\ntext\n\nOld style\n---------\n\n- item\n---\n\n    # code\n<!--\n# hidden\n-->\n## Set up\n\nagain\n";

    #[test]
    fn headings_are_told_from_code_and_comments() {
        let found: Vec<(usize, &str, usize, usize)> = Vec::new();
        let sections = outline(TEXT);
        let mut got = found;
        got.extend(
            sections
                .iter()
                .map(|s| (s.level, s.title.as_str(), s.from, s.to)),
        );
        assert_eq!(
            got,
            [
                (1, "Guide", 4, 31),
                (2, "Set up", 8, 18),
                (3, "On a Mac", 15, 18),
                (2, "Old style", 19, 28),
                (2, "Set up", 29, 31),
            ]
        );
    }

    #[test]
    fn a_heading_or_a_line_finds_its_section() {
        let sections = outline(TEXT);
        let at =
            |what: &str| -> Vec<usize> { find(&sections, what).iter().map(|s| s.from).collect() };
        assert_eq!(at("set  up"), [8, 29]);
        assert_eq!(at("## `Old` style"), [19]);
        assert_eq!(at("Mac"), [15]);
        assert_eq!(at("L17"), [15]);
        assert_eq!(at("5"), [4]);
        assert_eq!((at("2"), at("nothing"), at("**")), (vec![], vec![], vec![]));
    }
}
