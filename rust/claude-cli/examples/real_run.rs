//! Real short runs through this crate, the twin of `tools/real-ts.mjs`. Spends
//! model turns: run by hand only.
//!
//!   cargo run --example real_run -- <scenario> <program or relay> <work dir>
//!
//! Scenarios: plain, perm, hookmcp, interrupt, resume, timeout. `resume` needs a
//! `plain` run in the same work dir first.

#[path = "../tests/common/scenarios.rs"]
mod scenarios;

use std::path::PathBuf;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let which = args.next().ok_or("scenario")?;
    let executable = PathBuf::from(args.next().ok_or("program")?);
    let dir = PathBuf::from(args.next().ok_or("work dir")?);
    std::fs::create_dir_all(&dir)?;
    // Only what a login needs: nothing of the caller's Claude session leaks in.
    let env = ["HOME", "USER", "PATH", "TMPDIR", "RELAY_REAL", "RELAY_LOG"]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
        .collect();
    let model = std::env::var("LAB_MODEL").unwrap_or_else(|_| "claude-haiku-5-5".into());
    println!(
        "{:#}",
        scenarios::run(&which, executable, &dir, env, &model).await?
    );
    Ok(())
}
