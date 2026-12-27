//! Policy for user-initiated filesystem writes from the tree UI (ADR-0008).
//!
//! The caller is expected to have sandboxed each path already; this consults
//! the deny list, the secret list, size caps and structural rules only.

use serde::{Deserialize, Serialize};

use crate::fs_constants::{HARD_DENY_DIR_SEGMENTS, has_deny_segment, is_secret_file_name};
use crate::js;
use crate::paths::{lexical_path, physical_path, within};

/// Maximum bytes accepted by the editor `/save` route.
pub const WRITE_SIZE_MAX_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum FsWriteOp {
    CreateFile {
        path: String,
        bytes: u64,
    },
    CreateDir {
        path: String,
    },
    WriteFile {
        path: String,
        bytes: u64,
        overwrite: bool,
    },
    Rename {
        from: String,
        to: String,
    },
    Move {
        from: Vec<String>,
        to: String,
    },
    DeleteTrash {
        paths: Vec<String>,
    },
    DeletePermanent {
        paths: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FsWriteClass {
    Auto,
    Confirm,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FsWriteSeverity {
    Warn,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FsWriteDecision {
    pub class: FsWriteClass,
    pub reason: String,
    /// Only populated for `confirm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<FsWriteSeverity>,
}

fn auto(reason: impl Into<String>) -> FsWriteDecision {
    FsWriteDecision {
        class: FsWriteClass::Auto,
        reason: reason.into(),
        severity: None,
    }
}

fn deny(reason: impl Into<String>) -> FsWriteDecision {
    FsWriteDecision {
        class: FsWriteClass::Deny,
        reason: reason.into(),
        severity: None,
    }
}

fn confirm(reason: impl Into<String>, severity: FsWriteSeverity) -> FsWriteDecision {
    FsWriteDecision {
        class: FsWriteClass::Confirm,
        reason: reason.into(),
        severity: Some(severity),
    }
}

/// Classify a user-initiated filesystem op. `cwd` is the absolute project root.
pub fn fs_write_policy(op: &FsWriteOp, cwd: &str) -> FsWriteDecision {
    use FsWriteSeverity::{Danger, Warn};
    match op {
        FsWriteOp::CreateFile { path, bytes } | FsWriteOp::WriteFile { path, bytes, .. } => {
            if let Some(why) = deny_by_path(path, cwd) {
                return deny(why);
            }
            if *bytes > WRITE_SIZE_MAX_BYTES {
                return deny(format!(
                    "write exceeds {WRITE_SIZE_MAX_BYTES}-byte cap ({bytes} bytes)"
                ));
            }
            if is_secret_path(path) {
                return confirm("writing a secret-bearing file", Danger);
            }
            auto("write inside project, no sensitive match")
        }
        FsWriteOp::CreateDir { path } => match deny_by_path(path, cwd) {
            Some(why) => deny(why),
            None => auto("mkdir inside project"),
        },
        FsWriteOp::Rename { from, to } => {
            if let Some(why) = deny_by_path(from, cwd) {
                return deny(format!("rename source: {why}"));
            }
            if let Some(why) = deny_by_path(to, cwd) {
                return deny(format!("rename target: {why}"));
            }
            if from == to {
                return deny("rename to same path");
            }
            // A case-only rename silently no-ops on case-preserving volumes.
            if from.to_lowercase() == to.to_lowercase() {
                return confirm(
                    "rename only changes case — may no-op on case-insensitive filesystems",
                    Warn,
                );
            }
            if is_secret_path(from) || is_secret_path(to) {
                return confirm("rename touches a secret-bearing file", Danger);
            }
            auto("rename inside project")
        }
        FsWriteOp::Move { from, to } => {
            if from.is_empty() {
                return deny("move: empty source list");
            }
            for src in from {
                if let Some(why) = deny_by_path(src, cwd) {
                    return deny(format!("move source {src}: {why}"));
                }
                if is_same_or_parent(src, cwd) {
                    return deny(format!("move source {src} is the project root or above"));
                }
            }
            if let Some(why) = deny_by_path(to, cwd) {
                return deny(format!("move target: {why}"));
            }
            if from.iter().any(|p| is_secret_path(p)) {
                return confirm("move touches a secret-bearing file", Danger);
            }
            auto("move inside project")
        }
        FsWriteOp::DeleteTrash { paths } | FsWriteOp::DeletePermanent { paths } => {
            if paths.is_empty() {
                return deny("delete: empty path list");
            }
            for p in paths {
                if let Some(why) = deny_by_path(p, cwd) {
                    return deny(format!("delete source {p}: {why}"));
                }
                if is_same_or_parent(p, cwd) {
                    return deny("delete would remove the project root");
                }
            }
            if matches!(op, FsWriteOp::DeletePermanent { .. }) {
                return confirm(
                    format!(
                        "permanent delete of {} item(s) is irreversible",
                        paths.len()
                    ),
                    Danger,
                );
            }
            if paths.iter().any(|p| is_secret_path(p)) {
                return confirm("trashing a secret-bearing file", Danger);
            }
            auto("move to Trash is reversible")
        }
    }
}

/// A deny reason if the path is disallowed.
fn deny_by_path(p: &str, cwd: &str) -> Option<String> {
    if p.contains('\0') {
        return Some("path contains NUL byte".into());
    }
    let abs = absolute(p, cwd);
    if !within(&abs, cwd, false) {
        return Some(format!(
            "path escapes the project: {p}. Name a file inside {cwd}."
        ));
    }
    let lexical = relative_from_cwd(&lexical_path(&abs), &lexical_path(cwd));
    let physical = relative_from_cwd(
        &physical_path(&abs, false).unwrap_or_else(|| abs.clone()),
        &physical_path(cwd, false).unwrap_or_else(|| cwd.to_string()),
    );
    // git's and MARVIN's own folders are refused in any spelling: the volume
    // takes `.GIT` for `.git`. A project's `Build/` or `Vendor/` is its own.
    let spelled = |r: &str| {
        r.split('/')
            .map(|s| {
                let lower = s.to_lowercase();
                if OWN_DIRS.contains(&lower.as_str()) {
                    lower
                } else {
                    s.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("/")
    };
    let denied = [lexical, physical]
        .iter()
        .map(|r| spelled(r))
        .find(|r| has_deny_segment(r));
    if let Some(denied) = denied {
        let seg = HARD_DENY_DIR_SEGMENTS
            .iter()
            .find(|s| denied.split('/').any(|part| part == **s))
            .copied()
            .unwrap_or_default();
        return Some(format!("path contains deny-listed segment `{seg}`"));
    }
    None
}

const OWN_DIRS: &[&str] = &[".git", ".marvin", "graphify-out"];

fn absolute(p: &str, cwd: &str) -> String {
    if p.starts_with('/') {
        p.to_string()
    } else {
        format!("{cwd}/{p}")
    }
}

/// `p` below `cwd`, as a case-insensitive volume may also spell it.
fn relative_from_cwd(p: &str, cwd: &str) -> String {
    let (lower, root) = (p.to_lowercase(), cwd.to_lowercase());
    if lower.starts_with(&format!("{root}/")) {
        // `p.slice(cwd.length + 1)`, in UTF-16 units.
        let mut skip = js::len16(cwd) + 1;
        let mut chars = p.chars();
        while skip > 0 {
            match chars.next() {
                Some(c) => skip = skip.saturating_sub(c.len_utf16()),
                None => break,
            }
        }
        return chars.as_str().to_string();
    }
    if lower == root {
        String::new()
    } else {
        p.to_string()
    }
}

fn is_same_or_parent(p: &str, cwd: &str) -> bool {
    within(cwd, &absolute(p, cwd), false)
}

fn is_secret_path(p: &str) -> bool {
    is_secret_file_name(p.rsplit('/').next().unwrap_or(p))
}
