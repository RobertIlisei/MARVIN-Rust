//! Node's `path.posix`, on strings: nothing here reads the disk.

fn normalize_segments(path: &str, above_root: bool) -> String {
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => match out.last() {
                Some(&last) if last != ".." => {
                    out.pop();
                }
                _ if above_root => out.push(".."),
                _ => {}
            },
            s => out.push(s),
        }
    }
    out.join("/")
}

pub(crate) fn is_absolute(p: &str) -> bool {
    p.starts_with('/')
}

pub(crate) fn normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let absolute = is_absolute(p);
    let trailing = p.ends_with('/');
    let mut n = normalize_segments(p, !absolute);
    if n.is_empty() {
        return if absolute {
            "/".into()
        } else if trailing {
            "./".into()
        } else {
            ".".into()
        };
    }
    if trailing {
        n.push('/');
    }
    if absolute { format!("/{n}") } else { n }
}

/// `path.resolve(...parts)` with `cwd` for `process.cwd()`.
pub(crate) fn resolve(cwd: &str, parts: &[&str]) -> String {
    let mut joined = String::new();
    let mut absolute = false;
    for part in parts.iter().rev().copied().chain([cwd]) {
        if part.is_empty() {
            continue;
        }
        joined = if joined.is_empty() {
            part.to_string()
        } else {
            format!("{part}/{joined}")
        };
        if is_absolute(part) {
            absolute = true;
            break;
        }
    }
    let n = normalize_segments(&joined, !absolute);
    if absolute {
        format!("/{n}")
    } else if n.is_empty() {
        ".".into()
    } else {
        n
    }
}

/// `path.join(...)`.
pub(crate) fn join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .copied()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    normalize(&joined)
}

pub(crate) fn relative(cwd: &str, from: &str, to: &str) -> String {
    let (from, to) = (resolve(cwd, &[from]), resolve(cwd, &[to]));
    if from == to {
        return String::new();
    }
    let f: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let t: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; f.len() - common];
    out.extend(&t[common..]);
    out.join("/")
}

/// `path.dirname(p)`, as Node answers it: only the slash before the last
/// part is cut, so `a//b` gives `a/`.
pub(crate) fn dirname(p: &str) -> String {
    let bytes = p.as_bytes();
    let rooted = bytes.first() == Some(&b'/');
    let mut matched_slash = true;
    for (i, &b) in bytes.iter().enumerate().skip(1).rev() {
        if b != b'/' {
            matched_slash = false;
        } else if !matched_slash {
            if rooted && i == 1 {
                return "//".into();
            }
            return p.get(..i).unwrap_or(p).into();
        }
    }
    if rooted { "/".into() } else { ".".into() }
}

/// `path.basename(p)`.
pub(crate) fn basename(p: &str) -> &str {
    let t = p.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or(t)
}
