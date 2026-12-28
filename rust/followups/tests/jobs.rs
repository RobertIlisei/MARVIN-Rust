//! `background-jobs.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use common::jobs::{Jobbed, alive, until};
use marvin_followups::jobs::INTERRUPTED_JOB_REPORT_WINDOW_MS;
use marvin_sessions::meta::{Seed, read_session_meta, update_session_meta, upsert_session_meta};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::json;

fn signal(pid: i32, sig: Signal) {
    assert!(pid > 1);
    kill(Pid::from_raw(pid), sig).unwrap();
}

async fn quiet() {
    tokio::time::sleep(Duration::from_millis(600)).await;
}

#[tokio::test]
async fn a_finished_job_fires_a_completion_turn() {
    let j = Jobbed::new();
    j.start("echo marvin-job-ok");
    let rec = j.next_fire().await;
    let prompt = rec.text("prompt").unwrap();
    assert!(prompt.contains("echo marvin-job-ok") && prompt.contains("exit code 0"));
    assert_eq!(rec.0["depth"], 1);
    assert_eq!(rec.text("permissionStrategy"), Some("auto"));
}

#[tokio::test]
async fn a_job_is_held_to_the_floor_of_the_shell() {
    let j = Jobbed::new();
    let system = j
        .jobs
        .start("truncate -s 0 /etc", "t", j.ctx(json!({})))
        .unwrap_err();
    assert!(system.error.contains("/etc"), "{}", system.error);
    let tree = format!("{}/.marvin/worktrees/tab-mine", j.root);
    std::fs::create_dir_all(format!("{}/.marvin/worktrees/tab-other", j.root)).unwrap();
    std::fs::create_dir_all(&tree).unwrap();
    let sibling = j
        .jobs
        .start(
            "rm ../tab-other/none",
            "t",
            j.ctx(json!({"cwd": tree, "workDir": j.root})),
        )
        .unwrap_err();
    assert!(sibling.error.contains("another tab"), "{}", sibling.error);
    assert!(j.ledger_ids().is_empty());
}

#[tokio::test]
async fn a_long_output_keeps_head_and_tail_and_names_the_cut() {
    let j = Jobbed::new();
    j.start("echo FIRST-LINE; yes filler | head -c 6000; echo; echo LAST-LINE");
    let rec = j.next_fire().await;
    let prompt = rec.text("prompt").unwrap();
    assert!(prompt.contains("FIRST-LINE") && prompt.contains("LAST-LINE"));
    assert!(prompt.contains(" bytes elided]…"));
    assert!(prompt.len() < 4500);
}

#[tokio::test]
async fn success_steps_the_effort_down_and_failure_does_not() {
    let j = Jobbed::new();
    let ceiling = json!({"model": "claude-opus-5", "thinkingMode": "max"});
    j.start_with("true", "ok", ceiling.clone());
    assert_eq!(j.next_fire().await.text("effort"), Some("xhigh"));
    let other = Jobbed::new();
    other.start_with("exit 2", "fail", ceiling);
    assert_eq!(other.next_fire().await.text("effort"), None);
}

#[tokio::test]
async fn a_failing_job_is_framed_as_a_failure() {
    let j = Jobbed::new();
    j.start("exit 3");
    let rec = j.next_fire().await;
    let prompt = rec.text("prompt").unwrap();
    assert!(prompt.contains("exit code 3") && prompt.contains("did NOT succeed"));
}

#[tokio::test]
async fn a_cancelled_job_fires_nothing() {
    let j = Jobbed::new();
    let (id, _) = j.start("sleep 5");
    assert_eq!(j.jobs.list(Some("sess")).len(), 1);
    assert!(j.jobs.cancel(&id));
    quiet().await;
    assert!(j.fired().is_empty());
    assert!(j.jobs.list(Some("sess")).is_empty());
}

#[tokio::test]
async fn a_job_ended_by_sigterm_fires_nothing() {
    let j = Jobbed::new();
    let (_, pid) = j.start("sleep 5");
    signal(pid, Signal::SIGTERM);
    quiet().await;
    assert!(j.fired().is_empty());
}

#[tokio::test]
async fn a_crash_fires_a_failure_turn() {
    let j = Jobbed::new();
    let (_, pid) = j.start("sleep 5");
    signal(pid, Signal::SIGSEGV);
    let rec = j.next_fire().await;
    let prompt = rec.text("prompt").unwrap();
    assert!(prompt.contains("killed by signal SIGSEGV"), "{prompt}");
    assert!(prompt.contains("did NOT succeed"));
}

#[tokio::test]
async fn three_jobs_of_a_session_run_at_once_and_no_more() {
    let j = Jobbed::new();
    for _ in 0..3 {
        j.start("sleep 5");
    }
    assert!(j.jobs.start("sleep 5", "4", j.ctx(json!({}))).is_err());
}

#[tokio::test]
async fn a_running_job_is_in_the_ledger_until_it_ends() {
    let j = Jobbed::new();
    let (id, _) = j.start("sleep 0.2; echo done");
    assert_eq!(j.ledger_ids(), [id]);
    j.next_fire().await;
    assert!(j.ledger_ids().is_empty());
}

fn lost(j: &Jobbed, id: &str, age_ms: i64) {
    let started = marvin_base::js::iso(j.clock.now_ms() - age_ms);
    let row = json!({"jobs": [{"id": id, "command": "make fast", "reason": "fast band",
        "pid": 999_999, "startedAt": started, "ctx": j.ctx(json!({})).0}]});
    std::fs::write(j.ledger_file(), row.to_string()).unwrap();
}

#[tokio::test]
async fn a_lost_job_is_reported_at_boot_with_its_result_unknown() {
    let j = Jobbed::new();
    lost(&j, "lost-1", 10 * 60_000);
    assert_eq!(j.jobs.recover_interrupted(), (1, 0));
    let queued = j.wakeups.list(None, Some("sess"));
    let rec = queued
        .iter()
        .find(|w| w.text("id") == Some("lost-1"))
        .unwrap();
    let prompt = rec.text("prompt").unwrap();
    assert!(prompt.contains("cut off when MARVIN restarted") && prompt.contains("make fast"));
    assert_eq!(rec.text("permissionStrategy"), Some("auto"));
    assert!(j.ledger_ids().is_empty());
}

#[tokio::test]
async fn a_recovered_wait_is_marked_as_left_by_a_restart() {
    let j = Jobbed::new();
    let seed = Seed {
        work_dir: j.root.clone(),
        tree: json!({"mode": "shared"}),
        posture: json!({"model": "m"}),
    };
    let now = j.clock.now_ms();
    upsert_session_meta(&j.data, "proj", "sess", seed, &[], now).unwrap();
    let early = marvin_base::js::iso(now - 30 * 60_000);
    let patch = [("waitStretch", Some(json!({"since": early})))];
    update_session_meta(&j.data, "proj", "sess", &patch, now).unwrap();
    lost(&j, "lost-2", 10 * 60_000);
    assert_eq!(j.jobs.recover_interrupted(), (1, 0));
    assert_eq!(
        j.wakeups.list(None, Some("sess"))[0].text("cause"),
        Some("restart")
    );
    let meta = read_session_meta(&j.data, "proj", "sess").unwrap().unwrap();
    assert_eq!(
        meta["waitStretch"],
        json!({"since": early, "cause": "restart"})
    );
}

#[tokio::test]
async fn a_job_older_than_the_report_window_is_dropped() {
    let j = Jobbed::new();
    lost(&j, "old-1", INTERRUPTED_JOB_REPORT_WINDOW_MS + 60_000);
    assert_eq!(j.jobs.recover_interrupted(), (0, 1));
    assert!(j.ledger_ids().is_empty());
}

#[tokio::test]
async fn a_kill_from_outside_fires_a_stopped_turn_after_the_grace() {
    let j = Jobbed::new();
    j.jobs.set_stopped_grace(Duration::from_millis(100));
    let (_, pid) = j.start("sleep 5");
    signal(pid, Signal::SIGKILL);
    let rec = j.next_fire().await;
    let prompt = rec.text("prompt").unwrap();
    assert!(prompt.contains("killed by signal SIGKILL") && prompt.contains("out of memory"));
    assert!(j.ledger_ids().is_empty());
}

fn with_env_map(j: &Jobbed) -> String {
    std::fs::create_dir_all(format!("{}/.marvin", j.root)).unwrap();
    std::fs::write(
        format!("{}/.marvin/worktree.json", j.root),
        json!({"env": {"TESTCONTAINERS_REUSE_ENABLE": "false"}}).to_string(),
    )
    .unwrap();
    let tree = format!("{}/.marvin/worktrees/tab-x", j.root);
    std::fs::create_dir_all(&tree).unwrap();
    tree
}

#[tokio::test]
async fn a_job_in_a_tab_tree_gets_the_project_env_map() {
    let j = Jobbed::new();
    let tree = with_env_map(&j);
    j.start_with(
        "echo reuse=$TESTCONTAINERS_REUSE_ENABLE",
        "env",
        json!({"cwd": tree, "workDir": j.root}),
    );
    let rec = j.next_fire().await;
    assert!(rec.text("prompt").unwrap().contains("reuse=false"));
}

#[tokio::test]
async fn a_job_in_the_shared_checkout_gets_no_env_map() {
    let j = Jobbed::new();
    with_env_map(&j);
    j.start_with(
        "echo reuse=${TESTCONTAINERS_REUSE_ENABLE:-unset}",
        "env",
        json!({"workDir": j.root}),
    );
    let rec = j.next_fire().await;
    assert!(rec.text("prompt").unwrap().contains("reuse=unset"));
}

async fn cancelled_ends_both(command: &str) {
    let j = Jobbed::new();
    let (id, shell) = j.start(command);
    let child = j.child_pid("child.pid").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(j.jobs.cancel(&id));
    until(|| !alive(shell) && !alive(child)).await;
}

#[tokio::test]
async fn cancelling_ends_a_group_that_ignores_sigterm() {
    cancelled_ends_both("trap '' TERM; sleep 30 & echo $! > child.pid; wait").await;
}

#[tokio::test]
async fn cancelling_ends_a_child_that_ignores_sigterm() {
    cancelled_ends_both("(trap '' TERM; exec sleep 30) & echo $! > child.pid; wait").await;
}

// The original records a job of pid -1 that never ends.
#[tokio::test]
async fn a_shell_that_cannot_start_leaves_no_job() {
    let j = Jobbed::new();
    let gone = format!("{}/gone", j.root);
    let refused = j
        .jobs
        .start(
            "echo out",
            "t",
            j.ctx(json!({"cwd": gone, "workDir": gone})),
        )
        .unwrap_err();
    assert!(
        refused.error.starts_with("spawn failed"),
        "{}",
        refused.error
    );
    assert!(j.jobs.list(None).is_empty());
}

#[tokio::test]
async fn a_ledger_with_a_null_row_is_left_alone_at_boot() {
    let j = Jobbed::new();
    lost(&j, "lost-3", 10 * 60_000);
    let text = std::fs::read_to_string(j.ledger_file()).unwrap();
    let text = text.replacen('[', "[null,", 1);
    std::fs::write(j.ledger_file(), &text).unwrap();
    assert_eq!(j.jobs.recover_interrupted(), (0, 0));
    assert_eq!(std::fs::read_to_string(j.ledger_file()).unwrap(), text);
}
