#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use marvin_context::{ContextBlocks, ContextOptions, project_context};

/// A throw-away folder, resolved so that paths compare as written.
pub struct Dir {
    _keep: tempfile::TempDir,
    pub path: PathBuf,
}

pub fn dir() -> Dir {
    let keep = tempfile::tempdir().expect("temp");
    let path = fs::canonicalize(keep.path()).expect("real path");
    Dir { _keep: keep, path }
}

impl Dir {
    pub fn put(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.path.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        fs::write(&path, text).expect("write");
        path
    }

    pub fn link(&self, rel: &str, to: &Path) {
        let path = self.path.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("folders");
        std::os::unix::fs::symlink(to, path).expect("link");
    }

    pub fn str(&self) -> &str {
        self.path.to_str().expect("utf-8 path")
    }
}

pub fn age(path: &Path, seconds: u64) {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(at))
        .expect("set time");
}

pub async fn context(root: &Dir) -> ContextBlocks {
    let options = ContextOptions {
        first_message: true,
        env: Vec::new(),
        off: Vec::new(),
    };
    project_context(&root.path, options).await
}

/// The text from `heading` to the next `## `.
pub fn section(text: &str, heading: &str) -> String {
    let Some(start) = text.find(heading) else {
        return String::new();
    };
    let rest = &text[start..];
    let end = rest[heading.len()..]
        .find("\n## ")
        .map_or(rest.len(), |n| n + heading.len());
    rest[..end].to_string()
}
