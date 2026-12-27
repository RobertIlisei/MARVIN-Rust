//! `supervisor-queue-lock.ts`: one opener and one merge pass per project, over
//! all engines on the machine.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use marvin_base::paths::is_safe_project_dir;
use marvin_base::{fsx, json};
use nix::errno::Errno;
use nix::unistd::Pid;
use serde_json::json;

use crate::Supervisor;

pub const QUEUE_LOCK: &str = "queue.lock";
pub const MERGE_LOCK: &str = "merge.lock";

pub fn pid_alive(pid: i64) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    matches!(
        nix::sys::signal::kill(Pid::from_raw(pid), None),
        Ok(()) | Err(Errno::EPERM)
    )
}

/// An unreadable lock is stale.
fn holder(file: &Path) -> i64 {
    fsx::read_text(file)
        .ok()
        .and_then(|t| json::parse(&t))
        .and_then(|v| v["pid"].as_i64())
        .unwrap_or(0)
}

impl Supervisor {
    /// False when another living process holds it.
    pub fn acquire_lock(&self, project: &str, name: &str) -> bool {
        let own = i64::from(std::process::id());
        let Ok(dir) = self.ensure_dir(project) else {
            return false;
        };
        let file = dir.join(name);
        for _ in 0..2 {
            let made = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&file);
            match made {
                Ok(mut lock) => {
                    let line = json::stringify(&json!({"pid": own, "at": self.now_iso()}));
                    return lock.write_all(format!("{line}\n").as_bytes()).is_ok();
                }
                Err(why) if why.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return false,
            }
            let other = holder(&file);
            if other == own {
                return true;
            }
            if (other > 0 && pid_alive(other)) || fs::remove_file(&file).is_err() {
                return false;
            }
        }
        false
    }

    pub fn release_lock(&self, project: &str, name: &str) {
        if let Some(file) = self.dir(project).map(|d| d.join(name))
            && holder(&file) == i64::from(std::process::id())
        {
            // One that cannot be removed is taken over once this process is gone.
            let _ = fs::remove_file(file);
        }
    }

    /// At start: the locks whose process is gone.
    pub fn clear_stale_locks(&self, name: &str) -> Vec<String> {
        let own = i64::from(std::process::id());
        let mut cleared = Vec::new();
        let Ok(entries) = fs::read_dir(self.data.0.join("supervisor")) else {
            return cleared;
        };
        for entry in entries.flatten() {
            let Ok(project) = entry.file_name().into_string() else {
                continue;
            };
            if !is_safe_project_dir(&project) {
                continue;
            }
            let file = entry.path().join(name);
            if !file.exists() {
                continue;
            }
            let other = holder(&file);
            if other != own && other > 0 && pid_alive(other) {
                continue;
            }
            if fs::remove_file(&file).is_ok() {
                cleared.push(project);
            }
        }
        cleared
    }
}
