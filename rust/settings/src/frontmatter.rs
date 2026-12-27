//! `skill-frontmatter.ts`: the two keys of a `SKILL.md` header.

use std::sync::LazyLock;

use marvin_base::js;
use regex::Regex;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// A pattern of this crate, written with JavaScript's `\s` and `.`.
pub(crate) fn re(pattern: &str) -> Regex {
    let pattern = pattern
        .replace(r"\s", js::WS)
        .replace("<S>", &format!("[^{}]", &js::WS[1..js::WS.len() - 1]))
        .replace("<.>", js::DOT);
    // INFALLIBLE: every pattern is a literal of this crate, compiled by a test.
    #[allow(clippy::expect_used)]
    Regex::new(&pattern).expect("pattern")
}

static KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^([A-Za-z0-9_]+)\s*:\s*(<.>*)$"));
static BLOCK: LazyLock<Regex> = LazyLock::new(|| re(r"^([>|])[-+]?[0-9]?\s*(?:#<.>*)?$"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(r#"^['"](<.>*)['"]$"#));

pub fn parse(text: &str) -> Frontmatter {
    let mut out = Frontmatter::default();
    if !text.starts_with("---\n") {
        return out;
    }
    let Some(end) = text[4..].find("\n---").map(|i| i + 4) else {
        return out;
    };
    let lines: Vec<&str> = text[4..end].split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some(m) = KEY.captures(line) else {
            continue;
        };
        let key = m.get(1).map_or("", |g| g.as_str());
        let rest = js::trim(m.get(2).map_or("", |g| g.as_str()));
        let block = BLOCK.captures(rest);
        let mut body = Vec::new();
        while let Some(&next) = lines.get(i) {
            if !js::trim(next).is_empty() && !next.chars().next().is_some_and(js::is_ws) {
                break;
            }
            body.push(next);
            i += 1;
        }
        let value = match block {
            Some(b) if b.get(1).is_some_and(|g| g.as_str() == ">") => fold(&body),
            Some(_) => dedent(&body).join("\n"),
            None => {
                let cont = fold(&body);
                let joined = if cont.is_empty() {
                    rest.to_string()
                } else {
                    format!("{rest} {cont}")
                };
                QUOTED.replace(js::trim(&joined), "${1}").into_owned()
            }
        };
        match key {
            "name" => out.name = Some(value),
            "description" => out.description = Some(value),
            _ => {}
        }
    }
    out
}

/// Trailing blank lines dropped, the common indent removed.
fn dedent<'a>(body: &[&'a str]) -> Vec<&'a str> {
    let mut lines = body.to_vec();
    while lines.last().is_some_and(|l| js::trim(l).is_empty()) {
        lines.pop();
    }
    // In UTF-16 units; every JavaScript space is one.
    let strip = lines
        .iter()
        .filter(|l| !js::trim(l).is_empty())
        .map(|l| l.chars().take_while(|c| js::is_ws(*c)).count())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            let mut units = 0;
            let mut at = l.len();
            for (i, c) in l.char_indices() {
                if units >= strip {
                    at = i;
                    break;
                }
                units += c.len_utf16();
            }
            js::trim_end(&l[at..])
        })
        .collect()
}

/// A line break between text lines is a space, a blank line a line break.
fn fold(body: &[&str]) -> String {
    let mut out = String::new();
    let mut breaks = 0;
    for line in dedent(body) {
        if line.is_empty() {
            breaks += 1;
            continue;
        }
        if !out.is_empty() {
            if breaks > 0 {
                out.extend(std::iter::repeat_n('\n', breaks));
            } else {
                out.push(' ');
            }
        }
        out.push_str(line);
        breaks = 0;
    }
    out
}
