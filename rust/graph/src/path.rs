//! The parts of Node's `path` that reach an answer.

use std::path::Path;

use marvin_base::paths;

/// `path.join`: a second absolute part is appended, `.` and `..` are resolved.
pub fn join(base: &str, rest: &str) -> String {
    let joined = if rest.is_empty() {
        base.to_string()
    } else {
        format!("{base}/{rest}")
    };
    paths::resolve(Path::new(&joined)).display().to_string()
}

pub fn absolute(path: &str) -> String {
    paths::absolute(Path::new(path)).display().to_string()
}

/// `path.relative` of two paths.
pub fn relative(from: &str, to: &str) -> String {
    let (from, to) = (absolute(from), absolute(to));
    let parts = |p: &str| -> Vec<String> {
        p.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (from, to) = (parts(&from), parts(&to));
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; from.len() - shared];
    out.extend(to[shared..].iter().map(String::as_str));
    out.join("/")
}

pub fn basename(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}

/// `path.extname`, the dot included.
pub fn extname(path: &str) -> &str {
    let base = basename(path);
    match base.rfind('.') {
        Some(0) | None => "",
        Some(_) if base == ".." => "",
        Some(i) => &base[i..],
    }
}
