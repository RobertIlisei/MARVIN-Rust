//! `project-write.ts`: writes into a project's `.marvin/`, which never follow
//! a link the repository brought with it.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use marvin_base::fsx;

use crate::{njoin, safety};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// Worded for the person who asked.
    Refused(String),
    Failed(String),
}

impl WriteError {
    pub fn message(&self) -> &str {
        match self {
            WriteError::Refused(m) | WriteError::Failed(m) => m,
        }
    }
}

/// `<workDir>/.marvin/<name>`, refused when the folder leads outside the
/// project or the file is a link.
pub fn marvin_file(work_dir: &Path, name: &str) -> Result<PathBuf, WriteError> {
    let folder = njoin(work_dir, &[".marvin"]);
    if fs::symlink_metadata(&folder).is_ok() {
        // A link that leads nowhere fails `metadata` and is refused too.
        let inside = fs::metadata(&folder).is_ok() && {
            let (real, project) = (
                safety::resolved_path(&folder),
                safety::resolved_path(work_dir),
            );
            real != project && real.starts_with(project)
        };
        if !inside {
            return Err(WriteError::Refused(format!(
                "Refused: {} is a link that leads outside the project.",
                folder.display()
            )));
        }
    }
    let file = folder.join(name);
    if safety::is_link(&file) {
        return Err(WriteError::Refused(format!(
            "Refused: {} is a link.",
            file.display()
        )));
    }
    Ok(file)
}

/// Replace the file by one rename, which never follows a link at its name.
pub fn write(
    work_dir: &Path,
    name: &str,
    text: &str,
    mode: Option<u32>,
) -> Result<PathBuf, WriteError> {
    let target = marvin_file(work_dir, name)?;
    let folder = njoin(work_dir, &[".marvin"]);
    fs::create_dir_all(&folder)
        .map_err(|e| WriteError::Failed(fsx::node_error(&e, "mkdir", &folder)))?;
    let keep = mode.or_else(|| {
        fs::symlink_metadata(&target)
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.permissions().mode() & 0o777)
    });
    // What it holds was not seen by whoever asked, so it is not replaced.
    if let Err(why) = fs::File::open(&target)
        && why.kind() != std::io::ErrorKind::NotFound
    {
        return Err(WriteError::Failed(fsx::cannot_be_read(&target, &why)));
    }
    let mut tmp = target.clone().into_os_string();
    tmp.push(format!(".{}.tmp", safety::unique()));
    let tmp = PathBuf::from(tmp);
    let written = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(keep.unwrap_or(0o666))
        .open(&tmp)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, &target));
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(WriteError::Failed(fsx::node_error(&e, "open", &target)));
    }
    Ok(target)
}
