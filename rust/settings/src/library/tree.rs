//! What a skill or plugin folder holds, and one digest that stands for it.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use marvin_base::js;
use sha2::{Digest, Sha256};

use crate::provenance::SKILL_SOURCE_FILE;
use crate::safety::{Failure, MAX_FILES};

/// What programs leave in an installed folder without anybody changing it.
pub fn is_noise(name: &str) -> bool {
    matches!(
        name,
        ".DS_Store" | "__pycache__" | ".orphaned_at" | ".in_use" | ".git"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leaf {
    File { runs: bool, size: u64, sha: String },
    Link(String),
}

pub type Tree = BTreeMap<String, Leaf>;

fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn sha_of(text: &str) -> String {
    hex(Sha256::digest(text))
}

fn file_sha(path: &Path) -> Result<String, Failure> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut chunk = [0u8; 65536];
    loop {
        match file.read(&mut chunk)? {
            0 => return Ok(hex(hash.finalize())),
            n => hash.update(&chunk[..n]),
        }
    }
}

/// Every file and link of a folder; links are not followed. MARVIN's own
/// record at the top is not part of it.
pub fn read(root: &Path) -> Result<Tree, Failure> {
    let mut tree = Tree::new();
    walk(root, "", &mut tree)?;
    Ok(tree)
}

fn walk(dir: &Path, prefix: &str, tree: &mut Tree) -> Result<(), Failure> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            return Err(Failure::Refused(
                "It holds a name that cannot be shown.".into(),
            ));
        };
        if prefix.is_empty() && name == SKILL_SOURCE_FILE {
            continue;
        }
        if tree.len() > MAX_FILES {
            return Err(Failure::Refused(format!(
                "It holds more than {MAX_FILES} files."
            )));
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        let rel = format!("{prefix}{name}");
        if meta.is_symlink() {
            let target = fs::read_link(&path)?.to_string_lossy().into_owned();
            tree.insert(rel, Leaf::Link(target));
        } else if meta.is_dir() {
            walk(&path, &format!("{rel}/"), tree)?;
        } else if meta.is_file() {
            let leaf = Leaf::File {
                runs: meta.permissions().mode() & 0o111 != 0,
                size: meta.len(),
                sha: file_sha(&path)?,
            };
            tree.insert(rel, leaf);
        }
    }
    Ok(())
}

/// Paths, contents, executable bits and links of the whole folder in one line.
pub fn digest(tree: &Tree) -> String {
    let mut hash = Sha256::new();
    for (path, leaf) in tree {
        let line = match leaf {
            Leaf::File { runs, sha, .. } => format!("{path}\0{}\0{sha}\0", u8::from(*runs)),
            Leaf::Link(to) => format!("{path}\0link\0{to}\0"),
        };
        hash.update((line.len() as u64).to_be_bytes());
        hash.update(line.as_bytes());
    }
    format!("tree:{}", hex(hash.finalize()))
}

/// The same tree without what other programs leave behind.
pub fn without_noise(tree: &Tree) -> Tree {
    tree.iter()
        .filter(|(path, _)| !path.split('/').any(is_noise))
        .map(|(path, leaf)| (path.clone(), leaf.clone()))
        .collect()
}

pub fn digest_of(root: &Path) -> Result<String, Failure> {
    Ok(digest(&read(root)?))
}

/// Nothing in the folder was touched later than shortly after `iso`. The time
/// is the one no program sets.
pub fn untouched_since(root: &Path, iso: &str) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Some(at) = js::date_parse(iso).and_then(|ms| u64::try_from(ms).ok()) else {
        return false;
    };
    let limit = UNIX_EPOCH + Duration::from_millis(at) + Duration::from_secs(120);
    let Ok(limit) = limit.duration_since(UNIX_EPOCH) else {
        return false;
    };
    fn within(dir: &Path, limit: u64) -> bool {
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().all(|entry| {
            if is_noise(&entry.file_name().to_string_lossy()) {
                return true;
            }
            let path = entry.path();
            fs::symlink_metadata(&path).is_ok_and(|meta| {
                let early = u64::try_from(meta.ctime()).is_ok_and(|t| t <= limit);
                if meta.is_dir() {
                    within(&path, limit)
                } else {
                    early
                }
            })
        })
    }
    within(root, limit.as_secs())
}
