//! `supervisor-queue-opener.test.ts` on a real engine and real repositories:
//! the original injects the opener's dependencies, the port has none to
//! inject.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use engine_world::*;
use marvin_supervisor::Loop;
use marvin_turns::answer::Hand;
use marvin_turns::registry::Event;
use serde_json::{Value, json};

fn posture() -> Value {
    json!({"model": "claude-sonnet-5", "advisorModel": null, "thinkingMode": "medium",
        "permissionStrategy": "gated", "mode": "plan", "personality": "marvin"})
}

fn proposal(id: &str, extra: Value) -> Value {
    let mut p = json!({"id": id, "title": format!("Brief {id}"), "brief": format!("Do {id}"),
        "posture": posture(), "wider": []});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

fn world() -> World {
    let w = World::new(scripts(json!([
        {"name": "brief", "match": "Do ", "steps": [{"say": "Done."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    w
}

fn approve(w: &World, entries: &[Value]) {
    w.supervisor.approve_entries(PROJECT, entries).unwrap();
}

fn cap(w: &World, n: u64) {
    w.supervisor
        .set_user_cap(PROJECT, Some(&json!(n)), Hand::User)
        .unwrap();
}

fn queue(w: &World) -> Value {
    w.supervisor.read_queue(PROJECT)
}

fn entry(w: &World, id: &str) -> Value {
    queue(w)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap()
        .clone()
}

async fn open(w: &World) -> Vec<String> {
    w.supervisor.open_queued(PROJECT).await
}

fn lines(w: &World, verb: &str) -> Vec<Value> {
    w.ledger()
        .into_iter()
        .filter(|l| l["verb"] == verb)
        .collect()
}

fn meta(w: &World, session: &str) -> marvin_sessions::meta::Meta {
    marvin_sessions::meta::read_session_meta(&w.engine.data, PROJECT, session)
        .unwrap()
        .unwrap()
}

/// A tab the user opened by hand, a moment ago.
fn by_hand(w: &World, id: &str, closed: bool) {
    let seed = marvin_sessions::meta::Seed {
        work_dir: w.repo().display().to_string(),
        tree: json!({"mode": "shared"}),
        posture: posture(),
    };
    let patch: &[(&str, Option<Value>)] = if closed {
        &[("closedAt", Some("2027-01-15T08:00:00.000Z".into()))]
    } else {
        &[]
    };
    marvin_sessions::meta::upsert_session_meta(
        &w.engine.data,
        PROJECT,
        id,
        seed,
        patch,
        w.supervisor.now_ms(),
    )
    .unwrap();
}

fn metas(w: &World) -> usize {
    marvin_sessions::meta::list_session_metas(&w.engine.data, PROJECT)
        .unwrap_or_default()
        .len()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn queue_file(w: &World) -> std::path::PathBuf {
    w.supervisor.dir(PROJECT).unwrap().join("queue.json")
}

/// The sweep finds the queue by the folder's own name for the project, as it is
/// in the app. Closing a tab starts a sweep, so this comes before the close.
fn queue_where_the_sweep_looks(w: &World) {
    let slug = marvin_base::projects::slugify_work_dir(&w.repo().display().to_string());
    let held = queue(w);
    w.supervisor
        .update_queue(&slug, "opened", |q| {
            *q = held;
            Ok(())
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_entry_nobody_approved_never_opens() {
    let w = world();
    let base = json!({"title": "t", "brief": "Do forged", "posture": posture(), "wider": [],
        "approvedAt": "2027-01-15T08:00:00.000Z", "status": "queued"});
    let forged: Vec<Value> = [
        ("forged", None),
        ("model", Some("model")),
        ("sup", Some("supervisor")),
    ]
    .into_iter()
    .map(|(id, by)| {
        let mut e = base.clone();
        e["id"] = id.into();
        if let Some(by) = by {
            e["approvedBy"] = by.into();
        }
        e
    })
    .collect();
    std::fs::create_dir_all(queue_file(&w).parent().unwrap()).unwrap();
    std::fs::write(
        queue_file(&w),
        json!({"version": 1, "cap": 5, "entries": forged}).to_string(),
    )
    .unwrap();
    assert!(open(&w).await.is_empty());
    assert_eq!(metas(&w), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_entry_opens_once_at_its_posture() {
    let w = world();
    let mut wide = posture();
    wide["model"] = "claude-opus-5".into();
    approve(
        &w,
        &[proposal("A", json!({"posture": wide, "wider": ["model"]}))],
    );
    assert_eq!(open(&w).await, ["A"]);
    assert!(open(&w).await.is_empty());
    assert_eq!(metas(&w), 1);
    let e = entry(&w, "A");
    assert_eq!(
        (&e["approvedBy"], &e["status"]),
        (&json!("user"), &json!("opened"))
    );
    let session = e["openedSessionId"].as_str().unwrap();
    let tab = meta(&w, session);
    assert_eq!(tab.get("posture"), Some(&wide));
    assert_eq!(tab["tree"]["branch"], e["openedBranch"]);
    let opened = lines(&w, "queue.opened");
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert_eq!(
        (
            &opened[0]["tab"],
            &opened[0]["decision"],
            &opened[0]["reasonCode"]
        ),
        (&json!(session), &json!("act"), &json!("approved-queue"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_verb_of_the_supervisor_opens_a_queued_tab() {
    let w = world();
    w.state_edit(|s| s["autonomy"]["posture"] = "autonomous".into());
    let v = w.verbs();
    v.call(
        "propose_queue",
        &json!({"entries": [{"id": "A", "title": "t", "brief": "Do A"}]}),
    )
    .await;
    v.call("propose_guard", &json!({"command": "true"})).await;
    v.call("lower_cap", &json!({"to": 0, "reason": "alarm"}))
        .await;
    v.call("restore_cap", &json!({})).await;
    v.call("hold_queue_entry", &json!({"id": "A", "reason": "x"}))
        .await;
    assert_eq!(metas(&w), 0);
    assert_eq!(queue(&w)["entries"], json!([]));
    for verb in [
        "open_queued",
        "approve_queue",
        "release_entry",
        "raise_cap",
        "open_tab",
    ] {
        v.call(verb, &json!({"id": "A"})).await;
    }
    assert_eq!(metas(&w), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lock_a_living_process_holds_stops_the_opener() {
    let w = world();
    approve(&w, &[proposal("A", json!({}))]);
    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    let lock = queue_file(&w).with_file_name("queue.lock");
    std::fs::write(&lock, json!({"pid": other.id()}).to_string()).unwrap();
    assert!(open(&w).await.is_empty());
    assert_eq!(lines(&w, "queue.refused")[0]["reasonCode"], "lock-held");
    assert!(w.supervisor.clear_stale_locks("queue.lock").is_empty());
    assert!(lock.exists(), "a living holder's lock is left");
    other.kill().unwrap();
    other.wait().unwrap();
    // The holder is gone: the queue is not held shut.
    assert_eq!(open(&w).await, ["A"]);
    let held: Value = serde_json::from_str(&std::fs::read_to_string(&lock).unwrap()).unwrap();
    assert_eq!(held["pid"], std::process::id());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn starting_the_runtime_clears_a_dead_holders_lock() {
    let w = world();
    let lock = queue_file(&w).with_file_name("queue.lock");
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, json!({"pid": 2_147_483_646u32}).to_string()).unwrap();
    w.runtime.ensure();
    assert!(!lock.exists());
}

/// Ten kicks at once: the runtime folds them into one pass at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_burst_of_events_never_passes_the_cap() {
    let w = world();
    cap(&w, 2);
    w.runtime.ensure();
    approve(
        &w,
        &["A", "B", "C", "D", "E"].map(|id| proposal(id, json!({}))),
    );
    for _ in 0..10 {
        w.engine.turns.announce(Event {
            name: "turn.ended",
            data: Arc::new(json!({"projectId": PROJECT, "marvinSessionId": "other"})),
        });
    }
    w.until("two open and the third held", || {
        entry(&w, "C")["blocked"]["code"] == "cap"
    })
    .await;
    for id in ["A", "B"] {
        assert_eq!(entry(&w, id)["status"], "opened", "{id}");
    }
    assert_eq!(metas(&w), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_opened_by_hand_counts_against_the_default_cap() {
    let w = world();
    by_hand(&w, "by-hand", false);
    approve(&w, &[proposal("A", json!({}))]);
    assert!(open(&w).await.is_empty());
    let blocked = entry(&w, "A")["blocked"].clone();
    assert_eq!(blocked["code"], "cap");
    assert!(
        blocked["reason"]
            .as_str()
            .unwrap()
            .contains("1 tab open, cap 1"),
        "{blocked}"
    );
    by_hand(&w, "by-hand", true);
    assert_eq!(open(&w).await, ["A"]);
}

/// Nobody can tell whether it is open, so it takes a place under the cap.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_whose_record_cannot_be_read_counts_against_the_cap() {
    let w = world();
    by_hand(&w, "by-hand", false);
    let file = w.engine.data.session_meta_file(PROJECT, "by-hand").unwrap();
    std::fs::write(&file, "{").unwrap();
    approve(&w, &[proposal("A", json!({}))]);
    assert!(open(&w).await.is_empty());
    assert_eq!(entry(&w, "A")["blocked"]["code"], "cap");
    // Untouched for longer than an open tab may be: it holds nothing up.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(8 * 24 * 3600);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(open(&w).await, ["A"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tabs_that_cannot_be_listed_are_not_no_tabs() {
    use std::os::unix::fs::PermissionsExt;
    let w = world();
    by_hand(&w, "by-hand", false);
    approve(&w, &[proposal("A", json!({}))]);
    let dir = w.engine.data.sessions_dir(PROJECT).unwrap();
    let mode = |bits| std::fs::Permissions::from_mode(bits);
    std::fs::set_permissions(&dir, mode(0o000)).unwrap();
    let opened = open(&w).await;
    std::fs::set_permissions(&dir, mode(0o755)).unwrap();
    assert!(opened.is_empty());
    let blocked = entry(&w, "A")["blocked"].clone();
    assert_eq!(blocked["code"], "cap");
    assert!(
        blocked["reason"]
            .as_str()
            .unwrap()
            .contains("could not be read"),
        "{blocked}"
    );
}

/// A guard that is there and cannot be read is not "no guard".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_guard_that_cannot_be_read_holds_the_queue() {
    let w = world();
    approve(&w, &[proposal("A", json!({}))]);
    w.guard("exit 0");
    let mut held = queue(&w);
    held["guard"]["approvedAt"] = "yesterday".into();
    std::fs::write(queue_file(&w), held.to_string()).unwrap();
    assert!(open(&w).await.is_empty());
    assert_eq!(metas(&w), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_supervisor_lowers_the_cap_and_restores_it_and_never_raises_it() {
    let w = world();
    cap(&w, 3);
    w.state_edit(|s| s["autonomy"]["posture"] = "autonomous".into());
    let v = w.verbs();
    for to in [5, 3] {
        let said = v
            .call("lower_cap", &json!({"to": to, "reason": "alarm"}))
            .await;
        assert!(said.contains("never raise"), "{said}");
    }
    assert_eq!(queue(&w)["capLowered"], Value::Null);
    let said = v
        .call(
            "lower_cap",
            &json!({"to": 1, "reason": "test machine unreachable"}),
        )
        .await;
    assert!(
        said.to_lowercase().contains("lowered the cap from 3 to 1"),
        "{said}"
    );
    let q = queue(&w);
    assert_eq!(q["cap"], 3);
    assert_eq!(
        (&q["capLowered"]["to"], &q["capLowered"]["reason"]),
        (&json!(1), &json!("test machine unreachable"))
    );
    let said = v.call("lower_cap", &json!({"to": 2, "reason": "x"})).await;
    assert!(said.contains("never raise"), "{said}");
    approve(&w, &[proposal("A", json!({})), proposal("B", json!({}))]);
    assert_eq!(open(&w).await, ["A"]);
    let said = v.call("restore_cap", &json!({})).await;
    assert!(
        said.to_lowercase().contains("restored the cap to the user"),
        "{said}"
    );
    assert_eq!(queue(&w)["capLowered"], Value::Null);
    let said = v.call("restore_cap", &json!({})).await;
    assert!(said.contains("not lowered"), "{said}");
    let decisions = |verb: &str| -> Vec<Value> {
        lines(&w, verb)
            .iter()
            .map(|l| l["decision"].clone())
            .collect()
    };
    assert_eq!(
        decisions("lower_cap"),
        ["refuse", "refuse", "act", "refuse"]
    );
    assert_eq!(decisions("restore_cap"), ["act", "refuse"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn in_shadow_lowering_the_cap_is_a_proposal() {
    let w = world();
    cap(&w, 3);
    let said = w
        .verbs()
        .call("lower_cap", &json!({"to": 0, "reason": "alarm"}))
        .await;
    assert!(said.to_lowercase().contains("propos"), "{said}");
    assert_eq!(queue(&w)["capLowered"], Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_project_over_the_cap_waits_and_no_tab_is_closed() {
    let w = world();
    for id in ["one", "two", "three", "four"] {
        by_hand(&w, id, false);
    }
    approve(&w, &[proposal("A", json!({}))]);
    assert!(open(&w).await.is_empty());
    for id in ["one", "two", "three", "four"] {
        assert!(meta(&w, id).get("closedAt").is_none());
    }
    assert_eq!(metas(&w), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refusal_before_the_worktree_retries_and_one_after_never_reopens() {
    let w = world();
    cap(&w, 5);
    // A file where the worktrees go: the worktree cannot be made.
    let holder = w.repo().join(".marvin/worktrees");
    std::fs::create_dir_all(holder.parent().unwrap()).unwrap();
    std::fs::write(&holder, "in the way").unwrap();
    // The second brief is refused as a first message, after its tree exists.
    let secret = format!("Do B with ghp_{}", "a1B2c3D4".repeat(5));
    approve(
        &w,
        &[
            proposal("A", json!({})),
            proposal("B", json!({"brief": secret})),
        ],
    );
    assert!(open(&w).await.is_empty());
    let a = entry(&w, "A");
    assert_eq!(
        (&a["status"], &a["blocked"]["code"]),
        (&json!("queued"), &json!("worktree-failed"))
    );
    assert_eq!(
        lines(&w, "queue.refused")[0]["reasonCode"],
        "worktree-failed"
    );
    std::fs::remove_file(&holder).unwrap();
    assert_eq!(open(&w).await, ["A"]);
    open(&w).await;
    let b = entry(&w, "B");
    assert_eq!(b["status"], "failed", "{b}");
    let tabs = metas(&w);
    open(&w).await;
    assert_eq!(metas(&w), tabs);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_opening_a_crash_interrupted_is_held_for_the_user() {
    let w = world();
    approve(&w, &[proposal("A", json!({}))]);
    w.supervisor
        .update_queue(PROJECT, "opening", |q| {
            q["entries"][0]["status"] = "opening".into();
            Ok(())
        })
        .unwrap();
    assert!(open(&w).await.is_empty());
    assert_eq!(metas(&w), 0);
    let a = entry(&w, "A");
    assert_eq!(
        (&a["status"], &a["blocked"]["code"]),
        (&json!("failed"), &json!("interrupted"))
    );
    assert_eq!(w.actors("queue.refused"), ["runtime"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_supervisor_holds_the_queue() {
    let w = world();
    approve(&w, &[proposal("A", json!({}))]);
    let reply = w.supervisor.apply_action(
        &json!({"projectId": PROJECT, "action": "pause"}),
        Some(&w.token),
    );
    assert!(reply.is_ok());
    assert!(open(&w).await.is_empty());
    assert_eq!(entry(&w, "A")["blocked"]["code"], "supervisor");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_disk_floor_holds_an_entry() {
    // A floor no disk has.
    let w = World::with_env(
        scripts(json!([])),
        &[("MARVIN_WORKTREE_MIN_FREE_GB", "1000000000")],
    );
    w.start_supervisor(json!({}));
    approve(&w, &[proposal("A", json!({}))]);
    assert!(open(&w).await.is_empty());
    assert_eq!(
        entry(&w, "A")["blocked"]["code"],
        "disk",
        "{}",
        entry(&w, "A")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_entry_the_supervisor_held_is_skipped_until_the_user_releases_it() {
    let w = world();
    cap(&w, 5);
    approve(&w, &[proposal("A", json!({})), proposal("B", json!({}))]);
    w.supervisor
        .hold_entry(PROJECT, "A", "the plan deferred it")
        .unwrap();
    assert_eq!(open(&w).await, ["B"]);
    let blocked = entry(&w, "A")["blocked"].clone();
    assert_eq!(blocked["code"], "held");
    assert!(
        blocked["reason"]
            .as_str()
            .unwrap()
            .contains("the plan deferred it")
    );
    assert!(w.supervisor.release_entry(PROJECT, "A"));
    assert_eq!(open(&w).await, ["A"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_waits_for_a_branch_git_reads_as_merged_and_the_sweep_keeps_it() {
    let w = world();
    cap(&w, 5);
    approve(
        &w,
        &[
            proposal("A", json!({})),
            proposal("B", json!({"after": ["A"]})),
        ],
    );
    assert_eq!(open(&w).await, ["A"]);
    let a = entry(&w, "A");
    let branch = a["openedBranch"].as_str().unwrap().to_string();
    let session = a["openedSessionId"].as_str().unwrap().to_string();
    let blocked = entry(&w, "B")["blocked"].clone();
    assert_eq!(blocked["code"], "after");
    assert!(
        blocked["reason"].as_str().unwrap().contains(&branch),
        "{blocked}"
    );
    w.until("A's turn over", || {
        w.engine.turns.get(&session).is_none_or(|t| t.ended())
    })
    .await;
    let tab = meta(&w, &session);
    let tree = Path::new(tab["tree"]["path"].as_str().unwrap()).to_path_buf();
    std::fs::write(tree.join("a.txt"), "a\n").unwrap();
    git(&tree, &["add", "a.txt"]);
    git(&tree, &["commit", "-qm", "a"]);
    let repo = w.repo();
    let work_dir = repo.display().to_string();
    // The user merges in a terminal and closes the tab.
    git(
        &repo,
        &["merge", "-q", "--no-ff", "-m", "integrate", &branch],
    );
    queue_where_the_sweep_looks(&w);
    close_tab(&w, &session).await;
    let later = w.supervisor.now_ms() + 48 * 3_600_000;
    let state = async |w: &World| {
        let all = w
            .followups
            .trees
            .reconcile(&w.repo().display().to_string(), later)
            .await
            .unwrap();
        all.iter()
            .find(|r| r.get("branch") == Some(&json!(branch)))
            .and_then(|r| r.get("state").cloned())
    };
    assert_eq!(state(&w).await, Some(json!("merged")));
    w.followups.trees.sweep(&work_dir, later).await.unwrap();
    assert!(
        git(&repo, &["branch", "--list", &branch]).contains(&branch),
        "B waits on it"
    );
    assert_eq!(state(&w).await, Some(json!("merged")));
    assert_eq!(open(&w).await, ["B"]);
    queue_where_the_sweep_looks(&w);
    w.followups.trees.sweep(&work_dir, later).await.unwrap();
    assert_eq!(git(&repo, &["branch", "--list", &branch]), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_wake_it_and_its_own_bookkeeping_does_not() {
    let w = world();
    w.runtime.ensure();
    approve(&w, &[proposal("A", json!({})), proposal("B", json!({}))]);
    w.until("A", || entry(&w, "A")["status"] == "opened").await;
    w.until("B held", || entry(&w, "B")["blocked"]["code"] == "cap")
        .await;
    let session = entry(&w, "A")["openedSessionId"]
        .as_str()
        .unwrap()
        .to_string();
    w.until("A's turn over", || {
        w.engine.turns.get(&session).is_none_or(|t| t.ended())
    })
    .await;
    let refused = lines(&w, "queue.refused").len();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(entry(&w, "B")["status"], "queued");
    assert_eq!(lines(&w, "queue.refused").len(), refused);
    close_tab(&w, &session).await;
    w.until("B", || entry(&w, "B")["status"] == "opened").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_in_a_terminal_is_noticed_on_the_next_event() {
    let w = world();
    cap(&w, 5);
    w.runtime.ensure();
    approve(
        &w,
        &[
            proposal("A", json!({})),
            proposal("B", json!({"after": ["A"]})),
        ],
    );
    w.until("B waits for the merge", || {
        entry(&w, "A")["status"] == "opened" && entry(&w, "B")["blocked"]["code"] == "after"
    })
    .await;
    let a = entry(&w, "A");
    let session = a["openedSessionId"].as_str().unwrap().to_string();
    w.until("A's turn over", || {
        w.engine.turns.get(&session).is_none_or(|t| t.ended())
    })
    .await;
    let tab = meta(&w, &session);
    let tree = Path::new(tab["tree"]["path"].as_str().unwrap()).to_path_buf();
    std::fs::write(tree.join("a.txt"), "a\n").unwrap();
    git(&tree, &["add", "a.txt"]);
    git(&tree, &["commit", "-qm", "a"]);
    queue_where_the_sweep_looks(&w);
    close_tab(&w, &session).await;
    w.until("B still waits", || {
        entry(&w, "B")["blocked"]["code"] == "after"
    })
    .await;
    let branch = a["openedBranch"].as_str().unwrap();
    git(
        &w.repo(),
        &["merge", "-q", "--no-ff", "-m", "integrate", branch],
    );
    w.engine.turns.announce(Event {
        name: "turn.ended",
        data: Arc::new(json!({"projectId": PROJECT, "marvinSessionId": "other"})),
    });
    w.until("B", || entry(&w, "B")["status"] == "opened").await;
}
