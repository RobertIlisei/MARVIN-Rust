//! A lock file beside a data file that more than one process changes
//! (`file-lock.ts`).

use std::fs;
use std::io::{self, ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A change takes a few milliseconds; a lock older than this has no owner.
const STALE: Duration = Duration::from_secs(10);

/// `<target>.lock`, removed when dropped.
#[derive(Debug)]
pub struct Held(PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Waits, blocking, until this process alone holds the lock. Not reentrant,
/// and no substitute for a mutex between threads of this process.
pub fn hold(target: &Path) -> io::Result<Held> {
    let mut file = target.to_path_buf().into_os_string();
    file.push(".lock");
    let file = PathBuf::from(file);
    if let Some(dir) = file.parent().filter(|d| !d.exists()) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    loop {
        match fs::File::create_new(&file) {
            Ok(mut made) => {
                let _ = write!(made, "{}", std::process::id());
                return Ok(Held(file));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        // Gone by now means released between the two calls.
        if let Ok(at) = fs::metadata(&file).and_then(|m| m.modified()) {
            let now = SystemTime::now();
            let age = now
                .duration_since(at)
                .or_else(|_| at.duration_since(now))
                .unwrap_or_default();
            if age > STALE {
                let _ = fs::remove_file(&file);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
