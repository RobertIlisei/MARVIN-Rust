//! Node's `path`, `fs.realpathSync` and system error texts, where an answer or a
//! decision depends on them.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

/// `path.posix.normalize` of an absolute path, without a trailing slash.
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

/// `path.resolve(base, path)` with an absolute `base`.
pub fn resolve(base: &str, path: &str) -> String {
    if path.starts_with('/') {
        normalize(path)
    } else {
        normalize(&format!("{base}/{path}"))
    }
}

/// `path.relative` of two normalized absolute paths.
pub fn relative(from: &str, to: &str) -> String {
    let split = |p: &str| -> Vec<String> {
        p.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (from, to) = (split(from), split(to));
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out: Vec<String> = vec!["..".into(); from.len() - common];
    out.extend(to.into_iter().skip(common));
    out.join("/")
}

/// `path.join` of an absolute folder and one more name.
pub fn join(dir: &str, name: &str) -> String {
    normalize(&format!("{dir}/{name}"))
}

/// `path.basename`.
pub fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or_default()
}

/// `path.dirname` of a normalized absolute path.
pub fn dirname(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

/// `path.extname`.
pub fn extname(path: &str) -> &str {
    let base = basename(path);
    if base == ".." {
        return "";
    }
    match base.rfind('.') {
        Some(0) | None => "",
        Some(i) => &base[i..],
    }
}

/// `fs.promises.realpath`: libuv's `realpath(3)`.
pub fn realpath(path: &str) -> io::Result<String> {
    std::fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned())
}

/// `fs.realpathSync`, which is Node's own walk: links are followed and the
/// spelling of every other part is kept as it was given.
pub fn realpath_sync(path: &str) -> io::Result<String> {
    let mut todo: Vec<String> = normalize(path)
        .split('/')
        .rev()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut done = String::from("/");
    let mut seen = HashSet::new();
    let mut links = 0;
    while let Some(part) = todo.pop() {
        let next = join(&done, &part);
        let meta = std::fs::symlink_metadata(&next)?;
        if !meta.file_type().is_symlink() {
            done = next;
            continue;
        }
        links += 1;
        // A link met twice is resolved again; the count stops a loop.
        if links > 256 {
            return Err(io::Error::from_raw_os_error(62)); // ELOOP on macOS
        }
        seen.insert(next.clone());
        std::fs::metadata(&next)?;
        let target: PathBuf = std::fs::read_link(&next)?;
        let resolved = resolve(&done, &target.to_string_lossy());
        for rest in resolved.split('/').rev().filter(|s| !s.is_empty()) {
            todo.push(rest.to_string());
        }
        done = String::from("/");
    }
    Ok(done)
}

/// libuv's name and text for a system error.
fn errno(error: &io::Error) -> Option<(&'static str, &'static str)> {
    let raw = error.raw_os_error()?;
    #[cfg(target_os = "macos")]
    let (loop_, too_long, not_empty, quota) = (62, 63, 66, 69);
    #[cfg(not(target_os = "macos"))]
    let (loop_, too_long, not_empty, quota) = (40, 36, 39, 122);
    Some(match raw {
        1 => ("EPERM", "operation not permitted"),
        2 => ("ENOENT", "no such file or directory"),
        5 => ("EIO", "i/o error"),
        6 => ("ENXIO", "no such device or address"),
        13 => ("EACCES", "permission denied"),
        16 => ("EBUSY", "resource busy or locked"),
        17 => ("EEXIST", "file already exists"),
        18 => ("EXDEV", "cross-device link not permitted"),
        19 => ("ENODEV", "no such device"),
        20 => ("ENOTDIR", "not a directory"),
        21 => ("EISDIR", "illegal operation on a directory"),
        22 => ("EINVAL", "invalid argument"),
        23 => ("ENFILE", "file table overflow"),
        24 => ("EMFILE", "too many open files"),
        27 => ("EFBIG", "file too large"),
        28 => ("ENOSPC", "no space left on device"),
        30 => ("EROFS", "read-only file system"),
        n if n == loop_ => ("ELOOP", "too many symbolic links encountered"),
        n if n == too_long => ("ENAMETOOLONG", "name too long"),
        n if n == not_empty => ("ENOTEMPTY", "directory not empty"),
        n if n == quota => ("EDQUOT", "disk quota exceeded"),
        _ => return None,
    })
}

/// The `code` of the error Node would have thrown.
pub fn code(error: &io::Error) -> Option<&'static str> {
    errno(error).map(|(c, _)| c)
}

/// The message of the error Node would have thrown: `syscall 'a'`, and
/// `'a' -> 'b'` when two paths were given.
pub fn message(error: &io::Error, syscall: &str, paths: &[&str]) -> String {
    let Some((code, text)) = errno(error) else {
        return error.to_string();
    };
    let named: Vec<String> = paths.iter().map(|p| format!("'{p}'")).collect();
    if named.is_empty() {
        format!("{code}: {text}, {syscall}")
    } else {
        format!("{code}: {text}, {syscall} {}", named.join(" -> "))
    }
}

/// `String(e)` for the same error.
pub fn thrown(error: &io::Error, syscall: &str, paths: &[&str]) -> String {
    format!("Error: {}", message(error, syscall, paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_node_reads_them() {
        assert_eq!(resolve("/a/b", "../c/./d//"), "/a/c/d");
        assert_eq!(resolve("/a", "/../.."), "/");
        assert_eq!(relative("/a/b", "/a/b"), "");
        assert_eq!(relative("/a/b", "/a/..c"), "../..c");
        assert_eq!(relative("/a", "/a/..c"), "..c");
        assert_eq!(relative("/", "/a/b"), "a/b");
        assert_eq!(basename("/a/b/"), "b");
        assert_eq!(basename("/"), "");
        assert_eq!(dirname("/a"), "/");
        for (p, e) in [
            ("/x/.png", ""),
            ("a..png", ".png"),
            ("..", ""),
            ("..png", ".png"),
            ("a.", "."),
        ] {
            assert_eq!(extname(p), e, "{p}");
        }
    }
}
