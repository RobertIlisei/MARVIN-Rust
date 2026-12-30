//! `job-shutdown.test.ts`: quitting, and the jobs a killed engine left.

#![allow(clippy::unwrap_used)]

mod common;

use std::process::Command;
use std::time::{Duration, Instant};

use common::jobs::{Jobbed, alive, engine, until};
use marvin_turns::reaper::marker;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::json;

async fn quitting_ends_and_keeps(command: &str) {
    let j = Jobbed::new();
    let (id, leader) = j.start(command);
    let child = j.child_pid("child.pid").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = Instant::now();
    j.jobs.stop_for_shutdown();
    assert!(before.elapsed() < Duration::from_secs(2));
    until(|| !alive(leader) && !alive(child)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(j.fired().is_empty());
    assert!(j.wakeups.list(Some("proj"), None).is_empty());
    assert_eq!(j.ledger_ids(), [id]);

    let (_, _, next, ..) = engine(&j.data);
    assert_eq!(next.recover_interrupted().0, 1);
}

#[tokio::test]
async fn quitting_ends_a_job_that_stops_on_sigterm() {
    quitting_ends_and_keeps("sleep 30 & echo $! > child.pid; wait").await;
}

#[tokio::test]
async fn quitting_ends_a_job_that_ignores_sigterm() {
    quitting_ends_and_keeps("trap '' TERM; sleep 30 & echo $! > child.pid; wait").await;
}

#[tokio::test]
async fn quitting_keeps_a_job_that_answers_sigterm_with_success() {
    quitting_ends_and_keeps("trap 'exit 0' TERM; sleep 30 & echo $! > child.pid; wait").await;
}

#[tokio::test]
async fn a_quitting_engine_starts_no_job() {
    let j = Jobbed::new();
    j.jobs.stop_for_shutdown();
    assert!(j.jobs.start("true", "t", j.ctx(json!({}))).is_err());
}

/// A group leader adopted by launchd, as a killed engine leaves it.
async fn orphan(j: &Jobbed, name: &str) -> (i32, i32) {
    let script = "trap : EXIT\ntrap '' TERM; sleep 30 & echo $! > orphan.pid; wait";
    let out = Command::new("/bin/bash")
        .args([
            "-c",
            "set -m; /bin/bash -lc \"$1\" \"$2\" </dev/null >/dev/null 2>&1 & echo $!",
            "starter",
            script,
            name,
        ])
        .current_dir(&j.root)
        .output()
        .unwrap();
    let leader: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    j.mine.lock().unwrap().push(leader);
    (leader, j.child_pid("orphan.pid").await)
}

fn write(j: &Jobbed, pid: i32, offset_ms: i64) {
    let started = marvin_base::js::iso(j.clock.now_ms() + offset_ms);
    let row = json!({"jobs": [{"id": "job-1", "command": "x", "reason": "t",
        "pid": pid, "startedAt": started, "ctx": j.ctx(json!({})).0}]});
    std::fs::write(j.ledger_file(), row.to_string()).unwrap();
}

#[tokio::test]
async fn the_group_the_ledger_names_is_ended_before_the_job_is_reported() {
    let j = Jobbed::new();
    let (leader, child) = orphan(&j, &format!("marvin-job:{}:job-1", marker(&j.data))).await;
    write(&j, leader, 0);
    assert_eq!(j.jobs.stop_leftovers().await, 1);
    until(|| !alive(leader) && !alive(child)).await;
    assert_eq!(j.jobs.recover_interrupted().0, 1);
}

async fn left_alone(name: impl FnOnce(&Jobbed) -> String, offset_ms: i64) {
    let j = Jobbed::new();
    let name = name(&j);
    let (leader, child) = orphan(&j, &name).await;
    write(&j, leader, offset_ms);
    assert_eq!(j.jobs.stop_leftovers().await, 0);
    assert!(alive(leader) && alive(child));
    let _ = kill(Pid::from_raw(-leader), Signal::SIGKILL);
}

#[tokio::test]
async fn a_process_with_another_engines_marker_is_left_alone() {
    left_alone(|_| "marvin-job:other:job-1".into(), 0).await;
}

#[tokio::test]
async fn a_process_with_another_jobs_marker_is_left_alone() {
    left_alone(|j| format!("marvin-job:{}:job-2", marker(&j.data)), 0).await;
}

#[tokio::test]
async fn a_process_started_at_another_time_is_left_alone() {
    left_alone(|j| format!("marvin-job:{}:job-1", marker(&j.data)), -60_000).await;
}

#[tokio::test]
async fn a_ledger_pid_alone_is_never_signalled() {
    let j = Jobbed::new();
    write(&j, i32::try_from(std::process::id()).unwrap(), 0);
    assert_eq!(j.jobs.stop_leftovers().await, 0);
}

fn command_line(pid: i32) -> String {
    let out = Command::new("/bin/ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test]
async fn the_shell_stays_the_leader_and_carries_the_marker() {
    let j = Jobbed::new();
    j.jobs.set_stopped_grace(Duration::from_millis(50));
    let (id, leader) = j.start("sleep 30 & echo $! > child.pid; wait $!");
    let child = j.child_pid("child.pid").await;
    assert!(command_line(leader).contains(&format!("marvin-job:{}:{id}", marker(&j.data))));
    kill(Pid::from_raw(child), Signal::SIGKILL).unwrap();
    let rec = j.next_fire().await;
    assert!(
        rec.text("prompt")
            .unwrap()
            .contains("killed by signal SIGKILL")
    );
}
