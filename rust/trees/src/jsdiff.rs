//! `structuredPatch`, `applyPatch` and `reversePatch` of jsdiff 8.0.4
//! (BSD-3-Clause), for two whole texts: the hunks must be the original's,
//! and a general diff library splits them differently.

use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: i64,
    pub old_lines: i64,
    pub new_start: i64,
    pub new_lines: i64,
    pub lines: Vec<String>,
}

const CONTEXT: usize = 3;
const NO_NEWLINE: &str = "\\ No newline at end of file";

struct Component {
    count: usize,
    added: bool,
    removed: bool,
    previous: Option<Rc<Component>>,
}

/// A long chain dropped one link at a time, not by recursion.
impl Drop for Component {
    fn drop(&mut self) {
        let mut next = self.previous.take();
        while let Some(component) = next {
            next = match Rc::try_unwrap(component) {
                Ok(mut component) => component.previous.take(),
                Err(_) => None,
            };
        }
    }
}

#[derive(Clone)]
struct Path {
    old_pos: i64,
    last: Option<Rc<Component>>,
}

impl Path {
    fn add(&self, added: bool, removed: bool, old_step: i64) -> Self {
        let (count, previous) = match &self.last {
            Some(last) if last.added == added && last.removed == removed => {
                (last.count + 1, last.previous.clone())
            }
            last => (1, last.clone()),
        };
        Self {
            old_pos: self.old_pos + old_step,
            last: Some(Rc::new(Component {
                count,
                added,
                removed,
                previous,
            })),
        }
    }

    /// Follows the equal lines on a diagonal; returns the new position.
    fn extract_common(&mut self, new: &[&str], old: &[&str], diagonal: i64) -> i64 {
        let mut old_pos = self.old_pos;
        let mut new_pos = old_pos - diagonal;
        let mut common = 0;
        while new_pos + 1 < new.len() as i64
            && old_pos + 1 < old.len() as i64
            && old[(old_pos + 1) as usize] == new[(new_pos + 1) as usize]
        {
            new_pos += 1;
            old_pos += 1;
            common += 1;
        }
        if common > 0 {
            let previous = self.last.take();
            self.last = Some(Rc::new(Component {
                count: common,
                added: false,
                removed: false,
                previous,
            }));
        }
        self.old_pos = old_pos;
        new_pos
    }
}

fn last_component(old: &[&str], new: &[&str]) -> Option<Rc<Component>> {
    let (old_len, new_len) = (old.len() as i64, new.len() as i64);
    let max = old_len + new_len;
    let offset = max + 2;
    let mut best: Vec<Option<Path>> = vec![None; (2 * max + 5) as usize];
    let at = |diagonal: i64| (diagonal + offset) as usize;
    let mut first = Path {
        old_pos: -1,
        last: None,
    };
    let new_pos = first.extract_common(new, old, 0);
    if first.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
        return first.last;
    }
    best[at(0)] = Some(first);
    let (mut low, mut high) = (i64::MIN, i64::MAX);
    for length in 1..=max {
        let mut diagonal = low.max(-length);
        while diagonal <= high.min(length) {
            let d = diagonal;
            diagonal += 2;
            let remove = best[at(d - 1)].take();
            let add = best[at(d + 1)].as_ref();
            let can_add = add.is_some_and(|p| (0..new_len).contains(&(p.old_pos - d)));
            let can_remove = remove.as_ref().is_some_and(|p| p.old_pos + 1 < old_len);
            let mut base = match (add, &remove) {
                (Some(add), Some(remove))
                    if can_add && (!can_remove || remove.old_pos < add.old_pos) =>
                {
                    add.add(true, false, 0)
                }
                (Some(add), None) if can_add => add.add(true, false, 0),
                (_, Some(remove)) if can_remove => remove.add(false, true, 1),
                _ => {
                    best[at(d)] = None;
                    continue;
                }
            };
            let new_pos = base.extract_common(new, old, d);
            if base.old_pos + 1 >= old_len && new_pos + 1 >= new_len {
                return base.last;
            }
            if base.old_pos + 1 >= old_len {
                high = high.min(d - 1);
            }
            if new_pos + 1 >= new_len {
                low = low.max(d + 1);
            }
            best[at(d)] = Some(base);
        }
    }
    None
}

struct Change<'a> {
    added: bool,
    removed: bool,
    lines: Vec<&'a str>,
}

fn lines_of(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn changes<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Change<'a>> {
    let mut chain = Vec::new();
    let mut next = last_component(old, new);
    while let Some(c) = next {
        chain.push((c.count, c.added, c.removed));
        next = c.previous.clone();
    }
    let (mut o, mut n) = (0, 0);
    chain
        .into_iter()
        .rev()
        .map(|(count, added, removed)| {
            let lines = if removed {
                let lines = old[o..o + count].to_vec();
                o += count;
                lines
            } else {
                let lines = new[n..n + count].to_vec();
                n += count;
                if !added {
                    o += count;
                }
                lines
            };
            Change {
                added,
                removed,
                lines,
            }
        })
        .collect()
}

/// The hunks of `structuredPatch(…, {context: 3})`.
pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    let (old, new) = (lines_of(old), lines_of(new));
    let mut diff = changes(&old, &new);
    diff.push(Change {
        added: false,
        removed: false,
        lines: Vec::new(),
    });
    let mut out: Vec<Hunk> = Vec::new();
    let (mut old_start, mut new_start, mut old_line, mut new_line) = (0i64, 0i64, 1i64, 1i64);
    let mut range: Vec<String> = Vec::new();
    let context = |lines: &[&str]| lines.iter().map(|l| format!(" {l}")).collect::<Vec<_>>();
    for i in 0..diff.len() {
        let current = &diff[i];
        let lines = &current.lines;
        if current.added || current.removed {
            if old_start == 0 {
                old_start = old_line;
                new_start = new_line;
                if i > 0 {
                    let previous = &diff[i - 1].lines;
                    range = context(&previous[previous.len().saturating_sub(CONTEXT)..]);
                    old_start -= range.len() as i64;
                    new_start -= range.len() as i64;
                }
            }
            let sign = if current.added { '+' } else { '-' };
            range.extend(lines.iter().map(|l| format!("{sign}{l}")));
            if current.added {
                new_line += lines.len() as i64;
            } else {
                old_line += lines.len() as i64;
            }
        } else {
            if old_start != 0 {
                if lines.len() <= CONTEXT * 2 && i + 2 < diff.len() {
                    range.extend(context(lines));
                } else {
                    let size = lines.len().min(CONTEXT);
                    range.extend(context(&lines[..size]));
                    out.push(Hunk {
                        old_start,
                        old_lines: old_line - old_start + size as i64,
                        new_start,
                        new_lines: new_line - new_start + size as i64,
                        lines: std::mem::take(&mut range),
                    });
                    old_start = 0;
                    new_start = 0;
                }
            }
            old_line += lines.len() as i64;
            new_line += lines.len() as i64;
        }
    }
    for hunk in &mut out {
        let mut fixed = Vec::with_capacity(hunk.lines.len());
        for mut line in hunk.lines.drain(..) {
            if line.ends_with('\n') {
                line.pop();
                fixed.push(line);
            } else {
                fixed.push(line);
                fixed.push(NO_NEWLINE.to_string());
            }
        }
        hunk.lines = fixed;
    }
    out
}

/// `reversePatch`.
pub fn reverse(hunk: &Hunk) -> Hunk {
    Hunk {
        old_start: hunk.new_start,
        old_lines: hunk.new_lines,
        new_start: hunk.old_start,
        new_lines: hunk.old_lines,
        lines: hunk
            .lines
            .iter()
            .map(|l| {
                if let Some(rest) = l.strip_prefix('-') {
                    format!("+{rest}")
                } else if let Some(rest) = l.strip_prefix('+') {
                    format!("-{rest}")
                } else {
                    l.clone()
                }
            })
            .collect(),
    }
}

/// Windows line endings of the file against a patch without them, and back.
fn convert_line_endings(source: &str, lines: &[String]) -> Vec<String> {
    let crlf = source.contains("\r\n");
    let bare_lf = source.starts_with('\n')
        || source
            .as_bytes()
            .windows(2)
            .any(|w| w[1] == b'\n' && w[0] != b'\r');
    let mark = |l: &str| l.starts_with('\\');
    let ends = |l: &str| l.ends_with('\r');
    let next_is_mark = |i: usize| lines.get(i + 1).is_some_and(|n| mark(n));
    if crlf && !bare_lf && !lines.iter().any(|l| !mark(l) && ends(l)) {
        return lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                if mark(l) || ends(l) || next_is_mark(i) {
                    l.clone()
                } else {
                    format!("{l}\r")
                }
            })
            .collect();
    }
    let windows_patch = lines.iter().any(|l| ends(l))
        && lines
            .iter()
            .enumerate()
            .all(|(i, l)| mark(l) || ends(l) || next_is_mark(i));
    if !crlf && source.contains('\n') && windows_patch {
        return lines
            .iter()
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect();
    }
    lines.to_vec()
}

/// The replacement lines and the last old line taken, when the hunk fits
/// exactly at `at`.
fn fit<'a>(patch: &'a [String], lines: &[&'a str], at: i64) -> Option<(Vec<&'a str>, i64)> {
    let line = |i: i64| usize::try_from(i).ok().and_then(|i| lines.get(i).copied());
    let mut to = at;
    let mut out: Vec<&str> = Vec::new();
    let mut trailing = 0;
    for hunk_line in patch {
        let (operation, content) = match hunk_line.chars().next() {
            Some(c) => (c, &hunk_line[c.len_utf8()..]),
            None => (' ', ""),
        };
        match operation {
            '-' => {
                if line(to) != Some(content) {
                    return None;
                }
                to += 1;
                trailing = 0;
            }
            '+' => {
                out.push(content);
                trailing = 0;
            }
            ' ' => {
                if line(to) != Some(content) {
                    return None;
                }
                out.push(content);
                to += 1;
                trailing += 1;
            }
            _ => {}
        }
    }
    out.truncate(out.len() - trailing);
    Some((out, to - trailing as i64 - 1))
}

/// Where a hunk is tried: at its line, then ever further forward and back.
fn places(start: i64, min: i64, max: i64) -> impl Iterator<Item = i64> {
    let (mut forward, mut back_done, mut forward_done, mut offset) = (true, false, false, 1i64);
    std::iter::once(start).chain(std::iter::from_fn(move || {
        loop {
            if forward && !forward_done {
                if back_done {
                    offset += 1;
                } else {
                    forward = false;
                }
                if start + offset <= max {
                    return Some(start + offset);
                }
                forward_done = true;
            }
            if back_done {
                return None;
            }
            if !forward_done {
                forward = true;
            }
            if min <= start - offset {
                offset += 1;
                return Some(start - (offset - 1));
            }
            back_done = true;
        }
    }))
}

/// `applyPatch` with no fuzz; `None` when a hunk fits nowhere.
pub fn apply(source: &str, hunk: &Hunk) -> Option<String> {
    let patch = convert_line_endings(source, &hunk.lines);
    let mut lines: Vec<&str> = source.split('\n').collect();
    let (mut remove_eofnl, mut add_eofnl) = (false, false);
    let mut previous = "";
    for line in &patch {
        if line.starts_with('\\') {
            remove_eofnl |= previous.starts_with('+');
            add_eofnl |= previous.starts_with('-');
        }
        previous = line;
    }
    let ends_empty = |lines: &[&str]| lines.last() == Some(&"");
    if remove_eofnl {
        if add_eofnl {
            if ends_empty(&lines) {
                return None;
            }
        } else if ends_empty(&lines) {
            lines.pop();
        } else {
            return None;
        }
    } else if add_eofnl {
        if ends_empty(&lines) {
            return None;
        }
        lines.push("");
    }
    let max = lines.len() as i64 - hunk.old_lines;
    let (at, (replacement, last)) =
        places(hunk.old_start - 1, 0, max).find_map(|at| Some((at, fit(&patch, &lines, at)?)))?;
    let mut out: Vec<&str> = (0..at.max(0) as usize)
        .map(|i| lines.get(i).copied().unwrap_or(""))
        .collect();
    out.extend(replacement);
    out.extend(lines.iter().skip((last + 1).max(0) as usize));
    Some(out.join("\n"))
}
