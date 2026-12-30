//! How the files under `<data>/practice/` are written.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use marvin_base::{fsx, js, json};
use serde_json::Value;

/// What a change starts from: nothing when there is no file or it is no JSON.
/// One that is there and cannot be read is an error: it was not empty.
pub fn read(path: &Path) -> io::Result<Option<Value>> {
    match fsx::read_text(path) {
        Ok(text) => Ok(json::parse(&text)),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(io::Error::new(why.kind(), fsx::cannot_be_read(path, &why))),
    }
}

/// Atomic and private. A file that is there but is no JSON is kept beside the
/// new one, because it was read as empty and would otherwise be lost. One that
/// cannot be read stays, and nothing is written.
pub fn write(path: &Path, value: &Value) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    if read(path)?.is_none() && path.exists() {
        let mut kept = path.as_os_str().to_owned();
        kept.push(format!(".damaged-{}", js::now_ms()));
        fs::rename(path, PathBuf::from(kept))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(json::stringify_pretty(value).as_bytes()))
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}
