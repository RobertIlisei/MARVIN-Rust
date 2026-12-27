//! Folders MARVIN generates under its data folder. They are written whole beside
//! their place and then moved there, so no reader sees half of one and nothing
//! is written through a link.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use marvin_base::js;

/// `data/parts…`, each a real folder; nothing when one of them is a link or
/// cannot be made. The data folder itself may be a link the user set up.
pub(crate) fn folder(data: &Path, parts: &[&str]) -> Option<PathBuf> {
    fs::create_dir_all(data).ok()?;
    let mut path = data.to_path_buf();
    for part in parts {
        path.push(part);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if !is_folder(&path) {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(path)
}

/// A folder, not a link to one.
pub(crate) fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// A name no other writer uses, beside `target`.
pub(crate) fn staging(target: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut name = target.as_os_str().to_os_string();
    name.push(format!(
        ".tmp-{}-{:x}-{:x}",
        std::process::id(),
        js::now_ms(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(name)
}

fn discard(path: &Path) {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => drop(fs::remove_dir_all(path)),
        Ok(_) => drop(fs::remove_file(path)),
        Err(_) => {}
    }
}

/// Put the finished folder at `target`, over whatever is there. The staging
/// folder is gone either way.
pub(crate) fn publish(staged: &Path, target: &Path) -> bool {
    let done = if fs::symlink_metadata(target).is_ok() {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            staged,
            rustix::fs::CWD,
            target,
            rustix::fs::RenameFlags::EXCHANGE,
        )
        .is_ok()
    } else {
        fs::rename(staged, target).is_ok()
    };
    // After an exchange this is what was there before.
    discard(staged);
    done
}
