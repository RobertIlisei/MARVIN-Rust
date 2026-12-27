//! Files as Node reads and lists them, and its error texts.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// `fs.readFile(path, "utf-8")`: bad bytes become U+FFFD.
pub fn read_text(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// `fs.readdir`: the names, in byte order as libuv sorts them.
pub fn read_dir_names(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        names.push(entry?.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// `stats.mtimeMs`, computed as Node computes it.
pub fn mtime_ms(meta: &fs::Metadata) -> f64 {
    meta.mtime() as f64 * 1e3 + meta.mtime_nsec() as f64 / 1e6
}

/// Before a file of ours is written over: one that holds something its reader
/// could not take is moved beside it, so that nothing is lost.
pub fn keep_unreadable(path: &Path, readable: impl FnOnce(&serde_json::Value) -> bool) {
    if !fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return;
    }
    let Ok(text) = read_text(path) else {
        return;
    };
    if text.trim().is_empty() || crate::json::parse(&text).as_ref().is_some_and(readable) {
        return;
    }
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".unreadable-{}", crate::js::now_ms()));
    let aside = PathBuf::from(aside);
    if fs::rename(path, &aside).is_ok() {
        eprintln!(
            "[files] {} could not be read; kept as {}",
            path.display(),
            aside.display()
        );
    }
}

/// The message of the error Node would have thrown.
/// Write a whole file so that nobody ever reads, or leaves behind, half of it:
/// a temporary file beside the target, then a rename over it. Two processes
/// writing one path can still overwrite each other; neither can mix them.
/// A symlinked file is written through. Errors name `path`, not the temporary.
pub fn write_atomic(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tmp = target.clone().into_os_string();
    tmp.push(format!(
        ".{}.{:x}{:x}.tmp",
        std::process::id(),
        crate::js::now_ms(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let written = fs::write(&tmp, text)
        .map_err(|e| node_error(&e, "open", path))
        .and_then(|()| {
            fs::rename(&tmp, &target).map_err(|e| {
                let said = node_error(&e, "rename", path);
                format!("{said} -> '{}'", path.display())
            })
        });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

pub fn node_error(error: &io::Error, syscall: &str, path: &Path) -> String {
    let (code, text) = match error.kind() {
        io::ErrorKind::NotFound => ("ENOENT", "no such file or directory"),
        io::ErrorKind::PermissionDenied => ("EACCES", "permission denied"),
        io::ErrorKind::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        io::ErrorKind::NotADirectory => ("ENOTDIR", "not a directory"),
        io::ErrorKind::AlreadyExists => ("EEXIST", "file already exists"),
        io::ErrorKind::StorageFull => ("ENOSPC", "no space left on device"),
        io::ErrorKind::ReadOnlyFilesystem => ("EROFS", "read-only file system"),
        io::ErrorKind::InvalidFilename => ("ENAMETOOLONG", "name too long"),
        _ => return error.to_string(),
    };
    // Node names no path when the read of an open folder fails.
    if code == "EISDIR" && syscall == "read" {
        return format!("{code}: {text}, {syscall}");
    }
    format!("{code}: {text}, {syscall} '{}'", path.display())
}
