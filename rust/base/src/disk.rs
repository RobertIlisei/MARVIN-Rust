//! Room on the disk, and the floor under which a tab gets no copy of anything
//! (ADR-0122).

use std::path::Path;

use serde_json::Value;

use crate::{fsx, js, json};

const GB: f64 = (1u64 << 30) as f64;
const DEFAULT_MIN_FREE_GB: f64 = 10.0;
/// `.marvin/worktree.json` is part of the repository.
const MAX_CONFIG: u64 = 256 * 1024;

/// What a user may still fill on the volume of `dir`; None when the volume
/// does not say.
pub fn free_bytes(dir: &Path) -> Option<f64> {
    let st = nix::sys::statvfs::statvfs(dir).ok()?;
    Some(st.blocks_available() as f64 * st.fragment_size() as f64)
}

/// `minFreeGb` of a `.marvin/worktree.json`.
pub fn min_free_gb(config: &Value) -> Option<f64> {
    config
        .get("minFreeGb")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n >= 0.0 && *n <= 1024.0)
}

/// The project's own floor, if its file sets one.
pub fn project_min_free_gb(work_dir: &Path) -> Option<f64> {
    let file = work_dir.join(".marvin/worktree.json");
    let text = fsx::read_small(&file, MAX_CONFIG)?;
    min_free_gb(&json::parse(&text)?)
}

/// `MARVIN_WORKTREE_MIN_FREE_GB`, else the project's floor, else 10 GB. 0
/// switches the check off.
pub fn min_free_bytes(from_env: Option<&str>, project_gb: Option<f64>) -> f64 {
    if let Some(raw) = from_env {
        let gb = js::number(raw);
        if !js::trim(raw).is_empty() && gb.is_finite() && gb >= 0.0 {
            return gb * GB;
        }
    }
    match project_gb {
        Some(gb) if gb.is_finite() && gb >= 0.0 => gb * GB,
        _ => DEFAULT_MIN_FREE_GB * GB,
    }
}

/// An error when less than `min` would be left once `needed` bytes are written.
pub fn assert_room(dir: &Path, needed: f64, min: f64, what: &str) -> Result<(), String> {
    if min <= 0.0 {
        return Ok(());
    }
    match free_bytes(dir) {
        Some(free) if free - needed < min => {
            let writes = if needed > 0.0 {
                format!(", {:.1} GB to write", needed / GB)
            } else {
                String::new()
            };
            Err(format!(
                "not enough free disk space for {what}: {:.1} GB free{writes}, at least {:.1} GB required \
                 (lower it with MARVIN_WORKTREE_MIN_FREE_GB, or \"minFreeGb\" in .marvin/worktree.json)",
                free / GB,
                min / GB
            ))
        }
        // An unreadable volume is the write's to report, with a real error.
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_env_wins_over_the_project_and_the_project_over_the_default() {
        assert_eq!(min_free_bytes(Some("2"), Some(5.0)), 2.0 * GB);
        assert_eq!(min_free_bytes(Some("0"), None), 0.0);
        for unusable in [None, Some(""), Some(" "), Some("-1"), Some("many")] {
            assert_eq!(min_free_bytes(unusable, Some(5.0)), 5.0 * GB);
            assert_eq!(min_free_bytes(unusable, None), 10.0 * GB);
        }
    }

    #[test]
    fn the_projects_file_is_read_at_a_checking_boundary() {
        let dir = tempfile::tempdir().expect("dir");
        assert_eq!(project_min_free_gb(dir.path()), None);
        std::fs::create_dir(dir.path().join(".marvin")).expect("dir");
        for (text, want) in [
            (r#"{"minFreeGb": 3}"#, Some(3.0)),
            (r#"{"minFreeGb": -3}"#, None),
            (r#"{"minFreeGb": 5000}"#, None),
            (r#"{"minFreeGb": "3"}"#, None),
            ("not json", None),
        ] {
            std::fs::write(dir.path().join(".marvin/worktree.json"), text).expect("file");
            assert_eq!(project_min_free_gb(dir.path()), want, "{text}");
        }
    }

    #[test]
    fn what_is_to_be_written_counts() {
        let dir = tempfile::tempdir().expect("dir");
        let free = free_bytes(dir.path()).expect("a volume that says it");
        assert!(assert_room(dir.path(), 0.0, 1.0, "x").is_ok());
        assert!(assert_room(dir.path(), free * 2.0, 1.0, "x").is_err());
        assert!(assert_room(dir.path(), free * 2.0, 0.0, "x").is_ok());
        assert!(assert_room(dir.path(), 0.0, free * 2.0, "x").is_err());
    }
}
