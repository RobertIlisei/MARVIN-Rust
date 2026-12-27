//! The one reading of "where does this point" behind every path rule.
//!
//! A rule that compares path text is walked past by any other spelling of the
//! same file. So the rules expand what the shell would expand, resolve the
//! links the kernel would follow, and compare the result. What cannot be
//! resolved is `None`, and a caller treats `None` as outside.

use std::collections::HashMap;
use std::fs;

use unicode_normalization::UnicodeNormalization;

use crate::js::{self, js_re};
use crate::posix;
use crate::work;

/// Where a shell word is being read.
#[derive(Debug, Clone, Copy)]
pub struct PathAt<'a> {
    pub home: &'a str,
    /// Absolute, or relative to an unnamed start (`"."`); None when unknown.
    pub cwd: Option<&'a str>,
    /// What `$OLDPWD` holds; None when unknown.
    pub old_cwd: Option<&'a str>,
    /// Variables the command itself sets to a value the text shows.
    pub vars: Option<&'a HashMap<String, String>>,
}

impl<'a> PathAt<'a> {
    pub fn new(home: &'a str, cwd: Option<&'a str>) -> Self {
        PathAt {
            home,
            cwd,
            old_cwd: None,
            vars: None,
        }
    }
}

/// How much text the variables of one word may add.
const MAX_EXPANSION: usize = 1 << 20;

/// `~`, `$HOME`, `$PWD`, `$OLDPWD` and the command's own variables, filled in;
/// None if anything is left that only a shell could tell.
pub fn expand_word(raw: &str, at: PathAt) -> Option<String> {
    // The folders the session knows are put aside while the rest is judged: a
    // `$` in one of their names is not something left for a shell to expand.
    // The `/` in the marker keeps `{a,$HOME}` a list that steps out.
    let folders = [Some(at.home), at.cwd, at.old_cwd];
    let mut known: Vec<String> = Vec::new();
    // Returns how much of the value is not in `out`.
    let mut put = |out: &mut String, value: &str| -> usize {
        let under = folders.iter().flatten().any(|f| {
            !f.is_empty()
                && value
                    .strip_prefix(f)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        });
        if raw.contains('\0') || !under {
            out.push_str(value);
            return 0;
        }
        out.push_str(&format!("\0/{}\0", known.len()));
        known.push(value.to_string());
        value.len()
    };
    let mut text = String::new();
    let mut hidden = 0usize;
    let rest = if raw == "~" || raw.starts_with("~/") {
        hidden += put(&mut text, at.home);
        &raw[1..]
    } else if let Some(rest) = raw.strip_prefix("~+") {
        hidden += put(&mut text, at.cwd?);
        rest
    } else if raw.starts_with('~') {
        return None;
    } else {
        raw
    };
    let variable = js_re!(r"\$(?:\{([A-Za-z_]\w*)\}|([A-Za-z_]\w*))");
    let mut last = 0;
    for m in variable.captures_iter(rest) {
        let whole = m.get(0)?;
        let name = m.get(1).or_else(|| m.get(2)).map_or("", |g| g.as_str());
        let value = at.vars.and_then(|v| v.get(name)).map(String::as_str);
        let value = value.or(match name {
            "HOME" => Some(at.home),
            "PWD" => at.cwd,
            "OLDPWD" => at.old_cwd,
            "TMPDIR" => Some("/tmp"),
            _ => None,
        })?;
        text.push_str(&rest[last..whole.start()]);
        hidden += put(&mut text, value);
        last = whole.end();
        if text.len() + hidden > MAX_EXPANSION {
            return None;
        }
    }
    text.push_str(&rest[last..]);
    // `$(…)`, backticks, `${x:-y}`, `$1`, `$'…'`; a brace list or a dot-glob
    // can step out of its folder.
    let unsafe_form = text.contains(['$', '`'])
        || js_re!(r"\{[^}]*(?:\.\.|/)[^}]*\}").is_match(&text)
        || js_re!(r"(?:^|/)\.[^/]*[*?\[]").is_match(&text);
    if unsafe_form {
        return None;
    }
    if known.is_empty() {
        return Some(text);
    }
    let restored = js_re!(r"\x00/([0-9]+)\x00").replace_all(&text, |m: &regex::Captures<'_>| {
        let at = m.get(1).and_then(|n| n.as_str().parse::<usize>().ok());
        at.and_then(|n| known.get(n)).cloned().unwrap_or_default()
    });
    Some(restored.into_owned())
}

/// The absolute (or cwd-relative) path a shell word names, `..` still in it.
pub fn expand_path(raw: &str, at: PathAt) -> Option<String> {
    let text = expand_word(raw, at)?;
    if text.starts_with('/') {
        return Some(text);
    }
    let cwd = at.cwd?;
    if js_re!(r"^[\w.@-]+:").is_match(&text) {
        return None;
    }
    Some(format!("{cwd}/{text}"))
}

/// `.`, `..`, `//` and a trailing `/` taken out of the text.
pub fn lexical_path(path: &str) -> String {
    let mut n = posix::normalize(path);
    if n.len() > 1 && n.ends_with('/') {
        n.pop();
    }
    n
}

const MAX_LINKS: usize = 40;

/// The path as the kernel would walk it: each existing link followed, `..`
/// taken after the link before it. A missing tail is kept as written. None on
/// a loop. `keep_last` leaves a link in the final place alone.
pub fn physical_path(path: &str, keep_last: bool) -> Option<String> {
    if !path.starts_with('/') {
        return Some(lexical_path(path));
    }
    if !work::charge(js::len16(path)) {
        return None;
    }
    let mut done = String::from("/");
    // What is left to walk, the next segment last.
    let mut rest: Vec<String> = path.split('/').rev().map(str::to_string).collect();
    let mut links = 0;
    while let Some(segment) = rest.pop() {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            done = posix::dirname(&done);
            continue;
        }
        let next = if done == "/" {
            format!("/{segment}")
        } else {
            format!("{done}/{segment}")
        };
        let mut target = None;
        if !(keep_last && rest.is_empty()) {
            target = link_target(&next);
            if work::out_of_work() {
                return None;
            }
        }
        let Some(target) = target else {
            done = next;
            continue;
        };
        links += 1;
        if links > MAX_LINKS {
            return None;
        }
        if target.starts_with('/') {
            done = "/".into();
        }
        rest.extend(target.split('/').rev().map(str::to_string));
    }
    Some(done)
}

/// Where the link at `path` points; None when it is no link, or is not there.
fn link_target(path: &str) -> Option<String> {
    let ask = || match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::read_link(path)
            .ok()
            .map(|t| t.to_string_lossy().into_owned()),
        // Missing or unreadable: the text is all there is.
        _ => None,
    };
    work::lookup(format!("l{path}"), ask, None)
}

/// Which file `path` is; None when it is not there.
fn identity(path: &str) -> Option<(u64, u64)> {
    let ask = || fs::metadata(path).ok().map(|m| numbers(&m));
    work::lookup(format!("s{path}"), ask, None)
}

#[cfg(unix)]
fn numbers(m: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.ino(), m.dev())
}

#[cfg(not(unix))]
fn numbers(_: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

/// Does the volume holding `path` treat `A` and `a` as one name? Asked of the
/// deepest existing folder.
fn ignores_case(path: &str) -> bool {
    let by_platform = cfg!(any(target_os = "macos", windows));
    let mut at = path.to_string();
    loop {
        let name = posix::basename(&at);
        let flipped = if name == name.to_lowercase() {
            name.to_uppercase()
        } else {
            name.to_lowercase()
        };
        // Not there: ask a parent.
        let here = (flipped != name).then(|| identity(&at)).flatten();
        if let Some(here) = here {
            let other = posix::join(&[&posix::dirname(&at), &flipped]);
            return identity(&other) == Some(here);
        }
        if work::out_of_work() || at == "/" || at == "." {
            return by_platform;
        }
        at = posix::dirname(&at);
    }
}

/// A name as a case-insensitive volume compares it.
pub fn fold_name(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

/// The two places a path can mean: as the kernel walks it, and with `..` taken
/// out of the text first.
fn readings(path: &str, keep_last: bool) -> [Option<String>; 2] {
    [
        physical_path(path, keep_last),
        physical_path(&lexical_path(path), keep_last),
    ]
}

fn holds(dir: &str) -> impl Fn(&Option<String>) -> bool {
    let real = physical_path(dir, false).unwrap_or_else(|| lexical_path(dir));
    let fold = ignores_case(&real);
    let folded = move |p: &str| if fold { fold_name(p) } else { p.to_string() };
    let d = folded(&real);
    let below = if d == "/" {
        "/".to_string()
    } else {
        format!("{d}/")
    };
    move |path| {
        path.as_deref().is_some_and(|p| {
            let p = folded(p);
            p == d || p.starts_with(&below)
        })
    }
}

/// `path` is `dir` or in it, under every reading. For "may it be allowed".
pub fn within(path: &str, dir: &str, keep_last: bool) -> bool {
    readings(path, keep_last).iter().all(holds(dir))
}

/// `path` can be `dir` or in it, under some reading. For "must it be stopped".
pub fn may_be_within(path: &str, dir: &str, keep_last: bool) -> bool {
    readings(path, keep_last).iter().any(holds(dir))
}

/// Every spelling a name rule should look at, folded.
pub fn namings(path: &str) -> Vec<String> {
    let tidy = js_re!(r"/{2,}").replace_all(path, "/");
    let tidy = js_re!(r"/(?:\./)+").replace_all(&tidy, "/").into_owned();
    let lexical = lexical_path(path);
    let all = [
        Some(path.to_string()),
        Some(tidy),
        Some(lexical.clone()),
        physical_path(path, false),
        physical_path(&lexical, false),
    ];
    let mut seen: Vec<String> = Vec::new();
    for p in all.into_iter().flatten() {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    seen.iter().map(|p| fold_name(p)).collect()
}
