//! The git calls the commit rules make, each with the original's time limit, at
//! most four at once.

use marvin_base::spawn::StartAsync as _;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt as _;
use tokio::process::Command;
use tokio::sync::Semaphore;

const OUTPUT_MAX: u64 = 256 * 1024 * 1024;
pub(crate) const PARALLEL: usize = 4;

/// Standard output of `git -C dir args`, or the exit code of a git that answered
/// and said no.
pub(crate) async fn status(
    cap: &Semaphore,
    dir: &str,
    args: &[&str],
    limit_ms: u64,
) -> Result<String, Option<i32>> {
    let _permit = cap.acquire().await.map_err(|_| None)?;
    let mut child = Command::from(marvin_base::spawn::command("git", None))
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .start()
        .map_err(|_| None)?;
    let out = child.stdout.take().ok_or(None)?;
    let work = async move {
        let mut bytes = Vec::new();
        out.take(OUTPUT_MAX + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| None)?;
        if bytes.len() as u64 > OUTPUT_MAX {
            return Err(None);
        }
        let status = child.wait().await.map_err(|_| None)?;
        if !status.success() {
            return Err(status.code());
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    tokio::time::timeout(Duration::from_millis(limit_ms), work)
        .await
        .unwrap_or(Err(None))
}
