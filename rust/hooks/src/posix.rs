//! Node's `path` where it differs from `marvin_files::nodefs`.

use marvin_files::nodefs;

/// `path.join(a, b)`: normalised, a trailing slash of `b` kept.
pub fn join(a: &str, b: &str) -> String {
    let glued = match (a.is_empty(), b.is_empty()) {
        (true, true) => return ".".into(),
        (true, false) => b.to_string(),
        (false, true) => a.to_string(),
        (false, false) => format!("{a}/{b}"),
    };
    let absolute = glued.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in glued.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            other => parts.push(other),
        }
    }
    let mut out = parts.join("/");
    if out.is_empty() && !absolute {
        out.push('.');
    }
    if !out.is_empty() && glued.ends_with('/') {
        out.push('/');
    }
    if absolute {
        out.insert(0, '/');
    }
    out
}

/// `path.resolve(base, p)`; `base` is absolute.
pub fn resolve(base: &str, p: &str) -> String {
    nodefs::resolve(base, p)
}

/// `path.relative` of two paths that resolve against the same folder.
pub fn relative(from: &str, to: &str) -> String {
    nodefs::relative(&nodefs::normalize(from), &nodefs::normalize(to))
}

/// Where `target` lies from `cwd`, or nothing when that is outside it. A name
/// that only starts with two dots counts as outside, as in the original.
pub fn inside(cwd: &str, target: &str) -> Option<String> {
    let abs = if target.starts_with('/') {
        target.to_string()
    } else {
        join(cwd, target)
    };
    let rel = relative(cwd, &abs);
    (!rel.starts_with("..")).then_some(rel)
}
