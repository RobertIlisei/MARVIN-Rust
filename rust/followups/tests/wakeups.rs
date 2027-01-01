//! `wakeup-scheduler.test.ts`, and the limits the original holds elsewhere.

#![allow(clippy::unwrap_used)]

mod common;

use common::{Bench, PROJECT, SESSION, advance, input};
use marvin_base::paths::DataDir;
use marvin_followups::wakeups::{
    ArmStats, MAX_CHAIN_DEPTH, MAX_FIRE_DEFERRALS, MAX_JOB_DONE_DEFERRALS, MAX_PENDING_PER_SESSION,
    is_job_done,
};
use marvin_sessions::meta::{Seed, read_session_meta, upsert_session_meta};
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn carries_an_effort_only_when_one_was_given() {
    let b = Bench::new();
    let with = b
        .wakeups
        .schedule(&input(json!({"effort": "low"})))
        .unwrap();
    assert_eq!(with.text("effort"), Some("low"));
    let without = b.wakeups.schedule(&input(json!({}))).unwrap();
    assert!(!without.0.contains_key("effort"));
}

#[tokio::test(start_paused = true)]
async fn carries_whose_the_arming_turn_was() {
    let b = Bench::new();
    let marks = json!({"supervisorTouched": "message", "external": true, "fromTurn": "t1"});
    b.wakeups.schedule(&input(marks.clone())).unwrap();
    let held = b.wakeups.list(None, Some(SESSION)).pop().unwrap();
    for (key, value) in marks.as_object().unwrap() {
        assert_eq!(held.0.get(key), Some(value), "{:?}", held.0);
    }
}

#[tokio::test(start_paused = true)]
async fn schedules_and_persists() {
    let b = Bench::new();
    b.wakeups.schedule(&input(json!({}))).unwrap();
    let pending = b.wakeups.list(None, Some(SESSION));
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].text("reason"), Some("check build"));
    assert_eq!(pending[0].0["depth"], 1);
    assert!(b.file().exists());
}

#[tokio::test(start_paused = true)]
async fn refuses_delays_outside_the_window() {
    let b = Bench::new();
    for delay in [30, 100_000] {
        assert!(
            b.wakeups
                .schedule(&input(json!({"delaySeconds": delay})))
                .is_err()
        );
    }
    assert!(b.wakeups.list(None, None).is_empty());
}

#[tokio::test(start_paused = true)]
async fn caps_the_pending_wakeups_of_a_session() {
    let b = Bench::new();
    for _ in 0..MAX_PENDING_PER_SESSION {
        b.wakeups.schedule(&input(json!({}))).unwrap();
    }
    let over = b.wakeups.schedule(&input(json!({}))).unwrap_err();
    assert!(over.error.contains("cap"));
}

#[tokio::test(start_paused = true)]
async fn guards_the_chain_depth() {
    let b = Bench::new();
    let refused = b
        .wakeups
        .schedule(&input(json!({"schedulingDepth": MAX_CHAIN_DEPTH})))
        .unwrap_err();
    assert!(refused.error.contains("depth") && refused.chain_depth);
}

#[tokio::test(start_paused = true)]
async fn cancels_a_pending_wakeup_and_it_never_fires() {
    let b = Bench::new();
    let armed = b.wakeups.schedule(&input(json!({}))).unwrap();
    assert!(b.wakeups.cancel(armed.text("id").unwrap(), Some(PROJECT)));
    assert!(b.wakeups.list(None, None).is_empty());
    advance(700_000).await;
    assert!(b.started().is_empty());
}

#[tokio::test(start_paused = true)]
async fn fires_once_after_the_delay_and_clears_the_disk() {
    let b = Bench::new();
    b.wakeups.schedule(&input(json!({}))).unwrap();
    advance(600_000).await;
    let fired = b.started();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].text("reason"), Some("check build"));
    assert!(b.wakeups.list(None, None).is_empty());
    advance(3_600_000).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn re_arms_a_future_wakeup_at_boot_without_firing_it() {
    let b = Bench::new();
    b.write_file(&[&b.record(json!({}))]);
    let stats = b.wakeups.arm_all();
    assert_eq!((stats.armed, stats.fired_immediately), (1, 0));
    advance(0).await;
    assert!(b.started().is_empty());
    assert_eq!(b.wakeups.list(None, None).len(), 1);
    advance(600_000).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn fires_a_past_due_wakeup_exactly_once() {
    let b = Bench::new();
    b.write_file(&[&b.record(json!({"fireAt": b.clock.now_ms() - 5_000}))]);
    assert_eq!(b.wakeups.arm_all().fired_immediately, 1);
    advance(0).await;
    assert_eq!(b.started().len(), 1);
    assert!(b.wakeups.list(None, None).is_empty());
}

#[tokio::test(start_paused = true)]
async fn drops_a_wakeup_a_day_past_due() {
    let b = Bench::new();
    b.write_file(&[&b.record(json!({"fireAt": b.clock.now_ms() - 25 * 3_600_000}))]);
    assert_eq!(b.wakeups.arm_all().dropped, 1);
    advance(0).await;
    assert!(b.started().is_empty());
    assert!(b.wakeups.list(None, None).is_empty());
    let left: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(b.file()).unwrap()).unwrap();
    assert_eq!(left["wakeups"], json!([]));
}

#[tokio::test(start_paused = true)]
async fn a_second_arming_does_nothing() {
    let b = Bench::new();
    b.write_file(&[&b.record(json!({}))]);
    b.wakeups.arm_all();
    assert_eq!(b.wakeups.arm_all(), ArmStats::default());
    advance(600_000).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn yields_to_a_live_turn_and_re_arms() {
    let b = Bench::new();
    b.busy("sess-busy");
    b.wakeups
        .fire_now(b.record(json!({"id": "w-busy", "marvinSessionId": "sess-busy"})))
        .await;
    assert!(b.started().is_empty());
    let pending = b.wakeups.list(None, Some("sess-busy"));
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0["deferrals"], 1);
    assert!(pending[0].0["fireAt"].as_i64().unwrap() > b.clock.now_ms());
    b.idle("sess-busy");
    advance(20_000).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_report_of_a_job_starts_when_the_turn_ends() {
    let b = Bench::new();
    let done = |id: &str, tab: &str| {
        b.record(json!({"id": id, "marvinSessionId": tab,
            "reason": "background job done: make check"}))
    };
    for tab in ["ends", "goes-on"] {
        b.busy(tab);
        b.wakeups.fire_now(done(tab, tab)).await;
    }
    b.idle("ends");
    b.wakeups.place_freed(PROJECT);
    b.wakeups.place_freed(PROJECT);
    advance(1).await;
    assert_eq!(b.started().len(), 1);
    let waiting = b.wakeups.list(None, None);
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].0["deferrals"], 1);
    // The next one keeps its distance from the machine turn before it, and a
    // turn that ends elsewhere does not push it back.
    b.wakeups.note_machine_turn("ends");
    b.wakeups.fire_now(done("second", "ends")).await;
    advance(19_000).await;
    b.wakeups.place_freed(PROJECT);
    let kept = b.wakeups.list(None, Some("ends"));
    assert_eq!(kept[0].0["deferrals"], 1);
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn fires_at_once_when_the_session_is_idle() {
    let b = Bench::new();
    b.wakeups.fire_now(b.record(json!({"id": "w-idle"}))).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_turn_registered_after_the_check_is_seen_by_the_second_one() {
    let b = Bench::new();
    let record = b.record(json!({"id": "w-race"}));
    assert!(!b.wakeups.defer_if_busy(&record));
    assert!(b.wakeups.list(None, Some(SESSION)).is_empty());
    b.busy(SESSION);
    assert!(b.wakeups.defer_if_busy(&record));
    let pending = b.wakeups.list(None, Some(SESSION));
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].0["deferrals"], 1);
}

#[tokio::test(start_paused = true)]
async fn a_job_completion_outlives_the_twenty_minute_rule() {
    let b = Bench::new();
    assert!(is_job_done(
        &b.record(json!({"reason": "background job done: RED run"}))
    ));
    assert!(!is_job_done(&b.record(json!({"reason": "check build"}))));
    const { assert!(MAX_JOB_DONE_DEFERRALS > MAX_FIRE_DEFERRALS * 10) };
    b.busy(SESSION);
    b.wakeups
        .fire_now(b.record(json!({"id": "w-plain", "deferrals": MAX_FIRE_DEFERRALS})))
        .await;
    b.wakeups
        .fire_now(
            b.record(json!({"id": "w-job", "deferrals": MAX_FIRE_DEFERRALS,
            "reason": "background job done: commit through the pre-commit hook"})),
        )
        .await;
    b.wakeups
        .fire_now(b.record(
            json!({"id": "w-job-old", "deferrals": MAX_JOB_DONE_DEFERRALS,
            "reason": "background job done: x"}),
        ))
        .await;
    let pending = b.wakeups.list(None, Some(SESSION));
    let ids: Vec<_> = pending.iter().filter_map(|w| w.text("id")).collect();
    assert_eq!(ids, ["w-job"]);
    assert_eq!(pending[0].0["deferrals"], MAX_FIRE_DEFERRALS + 1);
    assert!(b.started().is_empty());
}

/// The tab ends its turn on that follow-up, so the user is told that it will
/// not come: at once, or when the turn that kept it back is over.
#[tokio::test(start_paused = true)]
async fn a_wakeup_that_is_given_up_is_told() {
    for (busy, key) in [(true, "pausedAside"), (false, "attention")] {
        let b = Bench::new();
        let data = DataDir(b.dir.path().to_path_buf());
        let seed = Seed {
            work_dir: "/tmp/project".into(),
            tree: json!({"mode": "shared"}),
            posture: json!({}),
        };
        upsert_session_meta(&data, PROJECT, SESSION, seed, &[], 1).unwrap();
        if busy {
            b.busy(SESSION);
        } else {
            b.host.rewinding.lock().unwrap().insert(SESSION.into());
        }
        let last = json!({"deferrals": MAX_FIRE_DEFERRALS});
        let mut supervisors = last.clone();
        supervisors["author"] = "supervisor".into();
        b.wakeups.fire_now(b.record(supervisors)).await;
        let item = |key: &str| {
            let meta = read_session_meta(&data, PROJECT, SESSION).unwrap().unwrap();
            meta.get(key).cloned()
        };
        assert_eq!(item(key), None, "the supervisor's message is not the tab's");
        b.wakeups.fire_now(b.record(last)).await;
        let told = item(key).expect("told");
        assert_eq!(
            (&told["kind"], &told["reason"]),
            (&json!("chain-cap"), &json!("dropped"))
        );
        assert!(
            told["excerpt"].as_str().unwrap().contains("check build"),
            "{told}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn machine_turns_of_a_session_are_a_minute_apart() {
    let b = Bench::new();
    b.wakeups.note_machine_turn(SESSION);
    b.wakeups.fire_now(b.record(json!({}))).await;
    assert!(b.started().is_empty());
    assert_eq!(b.wakeups.list(None, Some(SESSION)).len(), 1);
    advance(61_000).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn waits_for_a_rewind_to_end() {
    let b = Bench::new();
    b.host.rewinding.lock().unwrap().insert(SESSION.into());
    b.wakeups.fire_now(b.record(json!({}))).await;
    assert!(b.started().is_empty());
    b.host.rewinding.lock().unwrap().clear();
    advance(20_000).await;
    assert_eq!(b.started().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_stopping_engine_keeps_the_record_on_disk() {
    let b = Bench::new();
    b.wakeups.schedule(&input(json!({}))).unwrap();
    b.host
        .stopping
        .store(true, std::sync::atomic::Ordering::SeqCst);
    advance(600_000).await;
    b.wakeups.fire_now(b.record(json!({"id": "w-event"}))).await;
    assert!(b.started().is_empty());
    assert_eq!(b.wakeups.list(None, None).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_damaged_file_is_set_aside_before_it_is_written_over() {
    let b = Bench::new();
    std::fs::create_dir_all(b.file().parent().unwrap()).unwrap();
    std::fs::write(b.file(), "{\"wakeups\": [{\"id\": \"a\"").unwrap();
    b.wakeups.schedule(&input(json!({}))).unwrap();
    let aside = std::fs::read_dir(b.file().parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().contains(".json.unreadable-"))
        .unwrap();
    assert!(std::fs::read_to_string(aside).unwrap().contains("\"a\""));
    assert_eq!(b.wakeups.list(None, None).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_row_that_is_not_a_record_stays_in_the_file() {
    let b = Bench::new();
    std::fs::create_dir_all(b.file().parent().unwrap()).unwrap();
    std::fs::write(b.file(), "{\"wakeups\": [7]}").unwrap();
    b.wakeups.schedule(&input(json!({}))).unwrap();
    let file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(b.file()).unwrap()).unwrap();
    assert_eq!(file["wakeups"][0], 7);
    assert_eq!(file["wakeups"].as_array().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_file_with_a_null_row_is_refused_and_left_alone() {
    let b = Bench::new();
    std::fs::create_dir_all(b.file().parent().unwrap()).unwrap();
    std::fs::write(b.file(), "{\"wakeups\": [null]}").unwrap();
    assert!(b.wakeups.schedule(&input(json!({}))).is_err());
    assert_eq!(
        std::fs::read_to_string(b.file()).unwrap(),
        "{\"wakeups\": [null]}"
    );
}

/// What `change` answers while the file cannot be read; it is there as before.
fn unreadable<T>(file: &std::path::Path, change: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let allow = |mode| std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode));
    let before = std::fs::read(file).unwrap();
    allow(0o000).unwrap();
    let answer = change();
    allow(0o600).unwrap();
    assert_eq!(std::fs::read(file).unwrap(), before, "{}", file.display());
    answer
}

#[tokio::test(start_paused = true)]
async fn a_wakeup_file_that_cannot_be_read_is_never_replaced() {
    let b = Bench::new();
    b.wakeups.schedule(&input(json!({}))).unwrap();
    let refused = unreadable(&b.file(), || {
        b.wakeups.schedule(&input(json!({}))).unwrap_err()
    });
    assert!(
        refused.error.contains("cannot be read"),
        "{}",
        refused.error
    );
    assert_eq!(b.wakeups.list(None, None).len(), 1);
}
