//! Step 4 of the mandate plan on a real engine: how many tabs work at once,
//! and that a start has one identity.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use engine_world::*;
use marvin_supervisor::Loop;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

fn posture() -> Value {
    json!({"model": "claude-sonnet-5", "advisorModel": null, "thinkingMode": "medium",
        "permissionStrategy": "gated", "mode": "plan", "personality": "marvin"})
}

fn brief(id: &str, extra: Value) -> Value {
    let mut p = json!({"id": id, "title": format!("Brief {id}"), "brief": format!("Do {id}"),
        "posture": posture(), "wider": []});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// Every tab works until it is cancelled.
fn world() -> World {
    let w = World::new(scripts(json!([
        {"name": "work", "match": "Do ", "steps": [{"say": "Working."}, {"hang": true}]},
        {"name": "on", "match": "Go on", "steps": [{"say": "Working."}, {"hang": true}]},
    ])));
    w.start_supervisor(json!({}));
    w
}

fn queue(w: &World, hand: Hand, body: Value) -> (u16, Value) {
    let mut body = body;
    body["projectId"] = PROJECT.into();
    let reply = w
        .supervisor
        .queue_post(Some(&w.token), hand, body.to_string().as_bytes());
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

fn set(w: &World, body: Value) {
    let (status, said) = queue(w, Hand::User, body);
    assert_eq!(status, 200, "{said}");
}

fn view(w: &World) -> Value {
    w.supervisor.queue_view(PROJECT)
}

fn entry(w: &World, id: &str) -> Value {
    let all = view(w);
    let all = all["entries"].as_array().unwrap();
    all.iter().find(|e| e["id"] == id).unwrap().clone()
}

fn working(w: &World) -> usize {
    w.engine.turns.live_in(PROJECT).len()
}

fn opened(w: &World) -> usize {
    let all = view(w);
    let all = all["entries"].as_array().unwrap();
    all.iter().filter(|e| e["status"] == "opened").count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn working_tabs_and_open_tabs_are_limited_apart() {
    let w = world();
    set(&w, json!({"action": "cap", "cap": 2}));
    set(&w, json!({"action": "working", "limit": 1}));
    let all = [
        brief("A", json!({})),
        brief("B", json!({})),
        brief("C", json!({})),
    ];
    w.supervisor.approve_entries(PROJECT, &all).unwrap();
    w.until("the first tab works", || {
        opened(&w) == 1 && working(&w) == 1
    })
    .await;
    w.until("the second waits for a place", || {
        entry(&w, "B")["blocked"]["code"] == "working"
    })
    .await;
    assert_eq!(view(&w)["places"]["working"], 1);
    // The tab stops working and stays open: a place is free, and one tab may
    // still open.
    let first = entry(&w, "A")["openedSessionId"]
        .as_str()
        .unwrap()
        .to_string();
    w.engine.turns.cancel(&first, "user");
    w.until("the second opens", || opened(&w) == 2 && working(&w) == 1)
        .await;
    // Which of the two took the place is the pass's to say.
    let has = |id: &str| {
        entry(&w, id)["openedSessionId"]
            .as_str()
            .map(str::to_string)
    };
    let (second, last) = match has("B") {
        Some(b) => (b, "C"),
        None => (has("C").unwrap(), "B"),
    };
    w.engine.turns.cancel(&second, "user");
    w.until("the third waits for the cap", || {
        entry(&w, last)["blocked"]["code"] == "cap"
    })
    .await;
    assert_eq!((opened(&w), working(&w)), (2, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kind_of_work_has_places_of_its_own() {
    let w = world();
    set(&w, json!({"action": "cap", "cap": 5}));
    set(
        &w,
        json!({"action": "kind-limit", "kind": "review", "limit": 1}),
    );
    let all = [
        brief("A", json!({"kind": "review"})),
        brief("B", json!({"kind": "review"})),
        brief("C", json!({})),
    ];
    w.supervisor.approve_entries(PROJECT, &all).unwrap();
    // A full kind holds its own entries and nobody else's.
    w.until("A and C work", || opened(&w) == 2 && working(&w) == 2)
        .await;
    let b = entry(&w, "B");
    assert_eq!(
        (&b["status"], &b["blocked"]["code"]),
        (&json!("queued"), &json!("working"))
    );
    assert!(
        b["blocked"]["reason"].as_str().unwrap().contains("review"),
        "{b}"
    );
    assert_eq!(entry(&w, "C")["status"], "opened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_kinds_are_the_users_names() {
    let w = world();
    let propose = |kind: &str| {
        let list = json!([{"id": "A", "title": "t", "brief": "Do A", "kind": kind}]);
        w.supervisor
            .build_proposal(PROJECT, Some(&list), &posture(), &|_| Vec::new())
            .map(|p| p.entries[0]["kind"].clone())
    };
    let Err(why) = propose("review") else {
        panic!("a kind nobody named was taken");
    };
    assert!(why.contains("none"), "{why}");
    set(
        &w,
        json!({"action": "kind-limit", "kind": "review", "limit": 2}),
    );
    assert_eq!(propose("review").unwrap(), "review");
    assert!(propose("other").err().unwrap().contains("review"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_a_working_limit_the_cap_means_what_it_did() {
    let w = world();
    set(&w, json!({"action": "cap", "cap": 2}));
    let all = [
        brief("A", json!({})),
        brief("B", json!({})),
        brief("C", json!({})),
    ];
    w.supervisor.approve_entries(PROJECT, &all).unwrap();
    w.until("two work, the third waits", || {
        working(&w) == 2 && entry(&w, "C")["blocked"]["code"] == "cap"
    })
    .await;
    assert!(view(&w)["places"]["limit"].is_null());
}

fn due(w: &World, id: &str, late: i64) -> marvin_turns::host::WakeupRecord {
    let record = json!({"id": format!("w-{id}"), "marvinSessionId": id, "projectId": PROJECT,
        "cwd": w.repo(), "workDir": w.repo(), "model": "claude-opus-5-5", "advisorModel": null,
        "personality": "marvin", "permissionStrategy": "gated", "thinkingMode": "high",
        "prompt": "Go on", "reason": "the limit was reset", "depth": 1,
        "createdAt": "2027-01-15T08:00:00.000Z", "fireAt": w.supervisor.now_ms() - late});
    marvin_turns::host::WakeupRecord(record.as_object().unwrap().clone())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tabs_that_resume_together_stay_under_the_limit() {
    let w = world();
    set(&w, json!({"action": "working", "limit": 2}));
    for (i, id) in ["t0", "t1", "t2", "t3"].iter().enumerate() {
        w.tab(id, "gated");
        w.followups.wakeups.enqueue(due(&w, id, 10_000 - i as i64));
    }
    w.until("two work", || working(&w) == 2).await;
    w.until("two wait", || {
        view(&w)["places"]["waiting"].as_array().unwrap().len() == 2
    })
    .await;
    // Each with the time it was due, not the time of the last look.
    let places = view(&w)["places"].clone();
    for (i, one) in places["waitingSince"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        assert_eq!(one["sessionId"], places["waiting"][i], "{places}");
        let since = marvin_base::js::date_parse(one["since"].as_str().unwrap()).unwrap();
        assert!(w.supervisor.now_ms() - since >= 9_000, "{places}");
    }
    // The user's own turn is not asked, and counts.
    w.turn("mine", "Do my own thing");
    w.until("the user's turn runs", || working(&w) == 3).await;
    for _ in 0..2 {
        let one = w.engine.turns.live_in(PROJECT)[0].session.clone();
        w.engine.turns.cancel(&one, "user");
        w.until("it ended", || {
            w.engine
                .turns
                .live_in(PROJECT)
                .iter()
                .all(|t| t.session != one)
        })
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(working(&w) <= 2, "{}", working(&w));
    }
    w.until("the next goes on", || working(&w) == 2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn more_places_need_the_users_own_hand() {
    let w = world();
    let limit = |hand: Hand, n: Value| queue(&w, hand, json!({"action": "working", "limit": n})).0;
    // From no limit to one narrows.
    assert_eq!(limit(Hand::External, json!(3)), 200);
    assert_eq!(limit(Hand::External, json!(2)), 200);
    assert_eq!(limit(Hand::External, json!(3)), 403);
    assert_eq!(limit(Hand::External, Value::Null), 403);
    assert_eq!(limit(Hand::User, json!(4)), 200);
    for bad in [json!(21), json!(-1), json!(1.5), json!("2")] {
        assert_eq!(limit(Hand::User, bad), 400);
    }
    let kind = |hand: Hand, n: Value| {
        queue(
            &w,
            hand,
            json!({"action": "kind-limit", "kind": "k", "limit": n}),
        )
        .0
    };
    assert_eq!(kind(Hand::External, json!(1)), 200);
    assert_eq!(kind(Hand::External, json!(2)), 403);
    assert_eq!(kind(Hand::External, Value::Null), 403);
    assert_eq!(kind(Hand::User, Value::Null), 200);
    assert_eq!(view(&w)["places"]["limit"], 4);
    // Limits nobody can read are one tab at a time, not none.
    let file = w.supervisor.dir(PROJECT).unwrap().join("places.json");
    std::fs::write(file, "{").unwrap();
    assert_eq!(view(&w)["places"]["limit"], 1);
}

const CRASH_ROOT: &str = "START_CRASH_ROOT";
const CRASH_HOW: &str = "START_CRASH_HOW";

/// Every named point of a start, in its order.
const STEPS: [&str; 16] = [
    "start.asked",
    "start.opening",
    "start.recorded",
    "start.claimed",
    "before-marker",
    "after-marker",
    "after-add",
    "after-checkout",
    "before-record",
    "after-record",
    "start.tree",
    "start.listed",
    "start.made",
    "start.delegated",
    "start.sending",
    "start.sent",
];

fn quick() -> Value {
    scripts(json!([
        {"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]},
        {"name": "work", "match": "Do ", "steps": [{"say": "Done."}, {"result": {}}]},
    ]))
}

fn card(w: &World, request: &str) -> Value {
    let because = json!({"code": "human-only", "label": "Opening a tab is the user's act", "rule": "§4.7 topology"});
    let mut draft = marvin_supervisor::inbox::Draft::new(None, "new-tab", because, "shadow");
    draft.raw_act = json!({"tool": "new_session", "summary": "open a tab", "digest": "d"});
    draft.new_tab = json!({"firstMessage": "Do it"});
    draft.recommendation = json!({"actionId": "open", "text": "You asked"});
    draft.act = json!({"type": "new-tab", "requestId": request, "title": "Brief A",
        "posture": posture(), "grounds": [], "delegation": "answer-questions",
        "follow": {"until": "scope-met"}});
    w.supervisor.add_inbox_item(PROJECT, draft).unwrap()
}

async fn click(w: &World, item: &Value) -> (u16, Value) {
    let body = json!({"projectId": PROJECT, "id": item["id"], "actionId": "open"});
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
        .await;
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

/// The engine that dies in the middle of a start. A no-op on its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_child() {
    let (Ok(root), Ok(how)) = (std::env::var(CRASH_ROOT), std::env::var(CRASH_HOW)) else {
        return;
    };
    let w = World::over(std::path::Path::new(&root));
    w.supervisor.set_start_step(Box::new(die_at));
    w.start_supervisor(json!({}));
    if how == "queue" {
        let entry = [brief("A", json!({}))];
        w.supervisor.approve_entries(PROJECT, &entry).unwrap();
        w.supervisor.open_queued(PROJECT).await;
    } else if how == "pull" {
        ready_item(&w);
        w.supervisor.open_queued(PROJECT).await;
    } else if how.starts_with("mandate") {
        mandated(&w, &how).await;
        // The pass may be the runtime's own.
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    } else {
        let item = card(&w, "r1");
        click(&w, &item).await;
    }
    die_at("the end");
}

/// The user's mandate for opening tabs, on.
async fn give_open(w: &World, per_day: u64) {
    for mode in ["shadow", "on"] {
        let until = marvin_base::js::iso(w.supervisor.now_ms() + 3_600_000);
        let body = json!({"projectId": PROJECT, "action": "propose", "category": "open",
            "mode": mode, "perDay": per_day, "expiresAt": until});
        let reply =
            w.supervisor
                .mandates_post(Some(&w.token), Hand::User, body.to_string().as_bytes());
        let said: Value = serde_json::from_slice(&reply.body).unwrap();
        let body = json!({"projectId": PROJECT, "id": said["itemId"], "actionId": "approve"});
        let reply = w
            .supervisor
            .inbox_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
            .await;
        assert_eq!(reply.status, 200, "{said}");
    }
}

fn withdraw_all(w: &World) {
    for (m, _) in w.supervisor.mandates(PROJECT) {
        if !m.withdrawn {
            let body = json!({"projectId": PROJECT, "action": "withdraw", "id": m.id});
            let reply = w.supervisor.mandates_post(
                Some(&w.token),
                Hand::External,
                body.to_string().as_bytes(),
            );
            assert_eq!(reply.status, 200);
        }
    }
}

fn grounds() -> Value {
    json!([{"kind": "charter", "ref": "Postgres, not SQLite"}])
}

/// All a mandated opening needs.
async fn prepared(w: &World, per_day: u64) {
    w.tab("mine", "gated");
    w.begun("mine");
    let charter =
        json!({"projectId": PROJECT, "action": "charter", "text": "Postgres, not SQLite"});
    w.supervisor.apply_action(&charter, Some(&w.token)).unwrap();
    give_open(w, per_day).await;
    let cap = json!(9);
    w.supervisor
        .set_user_cap(PROJECT, Some(&cap), Hand::User)
        .unwrap();
}

async fn propose(w: &World, id: &str, text: &str) -> String {
    let list = json!({"entries": [{"id": id, "title": format!("Brief {id}"), "brief": text}],
        "grounds": grounds()});
    w.verbs().call("propose_queue", &list).await
}

/// The supervisor opens a tab with nobody's click: one of a list, or the one
/// the user's message asked for.
async fn mandated(w: &World, how: &str) {
    prepared(w, 5).await;
    let grounds = grounds();
    let said = if how == "mandate-queue" {
        let said = propose(w, "A", "Do A").await;
        w.supervisor.open_queued(PROJECT).await;
        said
    } else {
        let asked = w
            .supervisor
            .add_message_from(PROJECT, "Please open a tab", &[], Hand::User)
            .unwrap();
        let tab = json!({"requestId": asked["id"], "title": "Brief A", "firstMessage": "Do A",
            "grounds": grounds});
        w.verbs().call("new_session", &tab).await
    };
    println!("{said}");
}

/// A backlog item that the pull may start.
fn ready_item(w: &World) {
    set_policy(w, json!({}));
    add_item(w, "Do it");
    mark(w, "do-it", vec![]);
}

fn set_policy(w: &World, extra: Value) {
    let on = json!({"projectId": PROJECT, "action": "autonomy", "category": "nudges",
        "value": "autonomous"});
    w.supervisor.apply_action(&on, Some(&w.token)).unwrap();
    let root = w.repo().display().to_string();
    let mut policy = json!({"enabled": true, "stage": "on", "caps": {"perDay": 3},
        "posture": {"model": "claude-sonnet-5", "permissionStrategy": "gated"}});
    for (k, v) in extra.as_object().unwrap() {
        policy[k] = v.clone();
    }
    w.supervisor
        .set_pull_policy(PROJECT, &root, Some(&policy))
        .unwrap();
}

fn add_item(w: &World, title: &str) {
    let input = marvin_notes::backlog::AddInput {
        title: title.into(),
        body: Some("Why: it is wrong.\nWhere: a.rs:1\nEvidence: a run.\nHow to verify: a test.\nOut of scope: the rest.".into()),
        release: Some("1.0".into()),
        ..Default::default()
    };
    marvin_notes::backlog::add_backlog_item(&w.repo(), &input).unwrap();
}

fn mark(w: &World, slug: &str, tags: Vec<String>) {
    let root = w.repo().display().to_string();
    w.supervisor
        .mark_ready(
            PROJECT,
            &root,
            "owner",
            slug,
            vec![],
            tags,
            "small",
            &json!([]),
        )
        .unwrap();
}

fn act(w: &World, action: &str) {
    let body = json!({"projectId": PROJECT, "action": action});
    w.supervisor.apply_action(&body, Some(&w.token)).unwrap();
}

/// How often the first message stands in the conversations of the project.
fn first_messages(w: &World) -> usize {
    let dir = w.engine.data.sessions_dir(PROJECT).unwrap();
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .map(|e| {
            let text = std::fs::read_to_string(e.path()).unwrap();
            text.lines()
                .filter(|l| l.contains("\"turn.user\""))
                .filter(|l| l.contains("first-message") || l.contains("mandated-brief"))
                .count()
        })
        .sum()
}

/// Open tabs, their checkouts, their branches, what names them in the
/// registry, and what a creation leaves behind.
fn left(w: &World) -> [usize; 6] {
    let repo = w.repo();
    let trees = git(&repo, &["worktree", "list", "--porcelain"]);
    let branches = git(
        &repo,
        &["for-each-ref", "--format=%(refname)", "refs/heads/marvin"],
    );
    let folder = std::fs::read_dir(repo.join(".marvin/worktrees"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().into_string().unwrap())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    [
        w.metas().len(),
        trees.lines().filter(|l| l.starts_with("worktree ")).count() - 1,
        branches.lines().count(),
        folder.iter().filter(|n| n.starts_with("tab-")).count(),
        folder.iter().filter(|n| n.contains("creating")).count(),
        first_messages(w),
    ]
}

/// The child dies at the step; what the folders then hold goes on here.
fn died_at(first: &World, how: &str, step: &str) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture"])
        .env(CRASH_ROOT, &first.ground.root)
        .env(CRASH_HOW, how)
        .env(DIE_AT, step)
        .output()
        .unwrap();
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&out.status),
        Some(9),
        "{how} {step}: the engine did not get there\n{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

async fn one_tab_after(how: &str, step: &str) {
    let first = World::new(quick());
    died_at(&first, how, step);
    for again in 0..2 {
        let w = first.restarted();
        w.runtime.ensure();
        w.until(
            &format!("{how} {step} {again}: one tab with its message"),
            || first_messages(&w) == 1,
        )
        .await;
        if how == "queue" {
            w.until(&format!("{how} {step}: the entry is opened"), || {
                opened(&w) == 1
            })
            .await;
            assert_eq!(
                entry(&w, "A")["openedSessionId"],
                w.metas()[0]["marvinSessionId"]
            );
        } else if how == "pull" {
            let item = marvin_notes::backlog::get_backlog_item(&w.repo(), "do-it").unwrap();
            assert_eq!(item.status.as_str(), "doing", "{step}");
            assert_eq!(w.metas()[0]["marvinSessionId"], item.claimed_by.as_str());
            assert_eq!(w.metas()[0]["pulledItem"], "do-it");
        } else {
            w.until(&format!("{how} {step}: the card is settled"), || {
                w.supervisor
                    .open_inbox(PROJECT)
                    .iter()
                    .all(|i| i["kind"] != "new-tab")
            })
            .await;
        }
        w.until(&format!("{how} {step}: nothing works"), || working(&w) == 0)
            .await;
        // The opener looks again and finds nothing to do.
        w.supervisor.open_queued(PROJECT).await;
        assert_eq!(
            left(&w),
            [1, 1, 1, 1, 0, 1],
            "{how} {step} {again}\n{}",
            w.dump()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_opener_killed_at_any_step_opens_one_tab() {
    for step in STEPS {
        one_tab_after("queue", step).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_click_killed_at_any_step_opens_one_tab() {
    for step in &STEPS[2..] {
        one_tab_after("card", step).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pull_killed_at_any_step_opens_one_tab() {
    // The first two are of the queue.
    for step in &STEPS[2..] {
        one_tab_after("pull", step).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_request_twice_is_one_tab() {
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    // Two cards for one request, clicked together, and once more after a
    // restart.
    let (one, two) = (card(&w, "r1"), card(&w, "r1"));
    let (a, b) = tokio::join!(click(&w, &one), click(&w, &two));
    assert!(a.0 == 200 || b.0 == 200, "{a:?} {b:?}");
    w.until("it is told", || first_messages(&w) == 1).await;
    assert_eq!(left(&w), [1, 1, 1, 1, 0, 1]);
    let w = w.restarted();
    let three = card(&w, "r1");
    let (status, said) = click(&w, &three).await;
    // The opener may have settled the card already: its tab is there.
    assert!(status == 200 || status == 409, "{said}");
    assert_eq!(left(&w), [1, 1, 1, 1, 0, 1]);
}

/// Two passes that both found the entry waiting: the second gets the tab of
/// the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_passes_at_once_open_one_tab() {
    let limit = std::time::Duration::from_secs(20);
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    let came = Arc::new(AtomicUsize::new(0));
    let here = came.clone();
    w.supervisor.set_start_step(Box::new(move |step| {
        if step != "start.asked" {
            return;
        }
        here.fetch_add(1, Ordering::SeqCst);
        // Not on the thread's own time: the other pass may be next on it.
        tokio::task::block_in_place(|| {
            let since = std::time::Instant::now();
            while here.load(Ordering::SeqCst) < 2 && since.elapsed() < limit {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });
    }));
    let entry_a = [brief("A", json!({}))];
    w.supervisor.approve_entries(PROJECT, &entry_a).unwrap();
    let pass = || {
        let supervisor = w.supervisor.clone();
        tokio::spawn(async move { supervisor.open_queued(PROJECT).await })
    };
    let both = async { tokio::join!(pass(), pass()) };
    let (one, two) = tokio::time::timeout(3 * limit, both)
        .await
        .expect("both end");
    one.unwrap();
    two.unwrap();
    assert!(
        came.load(Ordering::SeqCst) >= 2,
        "only one pass began the start"
    );
    w.until("it is told and nothing works", || {
        first_messages(&w) == 1 && working(&w) == 0
    })
    .await;
    assert_eq!(left(&w), [1, 1, 1, 1, 0, 1], "{}", w.dump());
    assert_eq!(entry(&w, "A")["status"], "opened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_entry_removed_after_a_crash_leaves_nothing() {
    for step in ["after-add", "start.tree"] {
        let first = World::new(quick());
        died_at(&first, "queue", step);
        let w = first.restarted();
        assert!(w.supervisor.remove_entry(PROJECT, "A"), "{step}");
        w.supervisor.open_queued(PROJECT).await;
        assert_eq!(left(&w), [0, 0, 0, 0, 0, 0], "{step}\n{}", w.dump());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_does_not_go_on_while_the_stop_is_on() {
    let first = World::new(quick());
    died_at(&first, "queue", "start.tree");
    let w = first.restarted();
    act(&w, "stop-all");
    w.runtime.ensure();
    w.supervisor.open_queued(PROJECT).await;
    assert_eq!((w.metas().len(), first_messages(&w)), (0, 0));
    act(&w, "release");
    w.until("it goes on after the release", || first_messages(&w) == 1)
        .await;
    assert_eq!(left(&w), [1, 1, 1, 1, 0, 1]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn starts_that_cannot_be_read_start_nothing() {
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    let dir = w.supervisor.dir(PROJECT).unwrap();
    std::fs::write(dir.join("starts.json"), "{").unwrap();
    let entry = [brief("A", json!({}))];
    w.supervisor.approve_entries(PROJECT, &entry).unwrap();
    w.supervisor.open_queued(PROJECT).await;
    let (status, said) = click(&w, &card(&w, "r1")).await;
    assert_eq!(
        (status, &said["code"]),
        (500, &json!("start-unrecorded")),
        "{said}"
    );
    assert_eq!(left(&w), [0; 6]);
    assert_eq!(opened(&w), 0);
}

/// The first messages as the tabs were given them.
fn told(w: &World) -> String {
    let dir = w.engine.data.sessions_dir(PROJECT).unwrap();
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mandated_start_goes_on_while_its_mandate_stands() {
    for how in ["mandate-queue", "mandate-tab"] {
        let from = if how == "mandate-queue" { 0 } else { 2 };
        for step in &STEPS[from..] {
            let first = World::new(quick());
            died_at(&first, how, step);
            let w = first.restarted();
            w.runtime.ensure();
            w.until(&format!("{how} {step}: one tab with its message"), || {
                first_messages(&w) == 1
            })
            .await;
            w.until(&format!("{how} {step}: nothing works"), || working(&w) == 0)
                .await;
            w.supervisor.open_queued(PROJECT).await;
            // The user's own tab has a record and nothing else.
            assert_eq!(left(&w), [2, 1, 1, 1, 0, 1], "{how} {step}\n{}", w.dump());
            assert!(told(&w).contains("mandated-brief"), "{how} {step}");
        }
    }
}

/// Taken back whole, and the user is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mandated_start_without_its_mandate_becomes_a_card() {
    for how in ["mandate-queue", "mandate-tab"] {
        let from = if how == "mandate-queue" { 0 } else { 2 };
        for step in &STEPS[from..STEPS.len() - 1] {
            let first = World::new(quick());
            died_at(&first, how, step);
            let w = first.restarted();
            withdraw_all(&w);
            for _ in 0..2 {
                w.supervisor.open_queued(PROJECT).await;
            }
            assert_eq!(left(&w), [1, 0, 0, 0, 0, 0], "{how} {step}\n{}", w.dump());
            let state = w.supervisor.state(PROJECT);
            assert_eq!(state["delegation"], json!({}), "{how} {step}");
            assert!(
                w.supervisor
                    .list_follows(PROJECT, Some("open"), None)
                    .is_empty(),
                "{how} {step}"
            );
            let open = w.supervisor.open_inbox(PROJECT);
            assert_eq!(open.len(), 1, "{how} {step}\n{}", w.dump());
            if how == "mandate-queue" {
                assert_eq!(entry(&w, "A")["status"], "queued");
                assert!(w.supervisor.release_entry(PROJECT, "A"));
                w.supervisor.open_queued(PROJECT).await;
            } else {
                assert_eq!(open[0]["kind"], "new-tab");
                w.is_a_tab_card(&open[0]["newTab"]);
                let body = json!({"projectId": PROJECT, "id": open[0]["id"], "actionId": "open"});
                let reply = w
                    .supervisor
                    .inbox_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
                    .await;
                assert_eq!(reply.status, 200, "{how} {step}");
            }
            w.until(&format!("{how} {step}: the user's yes opens it"), || {
                first_messages(&w) == 1
            })
            .await;
            assert!(!told(&w).contains("mandated-brief"), "{how} {step}");
        }
    }
}

/// Work in a tab is never thrown away with its start, and the user is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_somebody_used_stays_when_its_mandate_ends() {
    for how in ["mandate-queue", "mandate-tab"] {
        let first = World::new(quick());
        died_at(&first, how, "start.made");
        let w = first.restarted();
        withdraw_all(&w);
        let folder = w.repo().join(".marvin/worktrees");
        let tree = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("tab-"))
            .unwrap();
        std::fs::write(tree.path().join("mine.txt"), "work\n").unwrap();
        w.supervisor.open_queued(PROJECT).await;
        let what = format!("{how}\n{}", w.dump());
        assert!(tree.path().join("mine.txt").exists());
        assert_eq!((w.metas().len(), first_messages(&w)), (2, 0));
        if how == "mandate-queue" {
            assert_eq!(entry(&w, "A")["status"], "failed", "{what}");
            continue;
        }
        let open = w.supervisor.open_inbox(PROJECT);
        assert_eq!(open.len(), 1, "{what}");
        assert_eq!(click(&w, &open[0]).await.0, 200, "{what}");
        w.until("the user's yes opens it", || first_messages(&w) == 1)
            .await;
        assert!(tree.path().join("mine.txt").exists());
    }
}

/// A turn that failed and whose program stays: once as it waits for more
/// input, once as it also ignores a polite end.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_turn_whose_program_stays_frees_its_place() {
    let failed = json!({"result": {"subtype": "error_during_execution", "is_error": true,
        "result": "it broke"}});
    let w = World::new(scripts(json!([
        {"name": "stays", "match": "Do A", "steps": [{"say": "Working."}, failed]},
        {"name": "stubborn", "match": "Do B",
            "steps": [{"ignore_term": true}, {"say": "Working."}, failed, {"hang": true}]},
        {"name": "next", "match": "Do C", "steps": [{"say": "Done."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    set(&w, json!({"action": "cap", "cap": 5}));
    set(&w, json!({"action": "working", "limit": 1}));
    let all = ["A", "B", "C"].map(|id| brief(id, json!({})));
    w.supervisor.approve_entries(PROJECT, &all).unwrap();
    // Each gets its place when the one before is over.
    w.until("the last one opens", || opened(&w) == 3).await;
    w.until("nothing works", || working(&w) == 0).await;
    let ends = |id: &str| {
        let session = entry(&w, id)["openedSessionId"].clone();
        let all = w.metas();
        let meta = all.iter().find(|m| m["marvinSessionId"] == session);
        meta.unwrap()["lastTurn"].clone()
    };
    for id in ["A", "B"] {
        assert_eq!(ends(id)["outcome"], "error", "{id}: {}", ends(id));
    }
    assert_eq!(ends("C")["outcome"], "completed", "{}", ends("C"));
}

fn last_line(w: &World, verb: &str) -> Value {
    let mut all = w.ledger();
    all.retain(|l| l["verb"] == verb && l["decision"] == "act");
    all.pop().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mandate_opens_an_entry_and_the_policy_a_pulled_tab() {
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    prepared(&w, 5).await;
    let said = propose(&w, "A", "Do A").await;
    w.until("the entry opens without a click", || opened(&w) == 1)
        .await;
    assert_eq!(entry(&w, "A")["approvedBy"], "supervisor", "{said}");
    assert!(w.supervisor.open_inbox(PROJECT).is_empty());
    ready_item(&w);
    w.supervisor.open_queued(PROJECT).await;
    w.until("the item is pulled", || {
        !last_line(&w, "pull.opened").is_null()
    })
    .await;
    let line = last_line(&w, "pull.opened");
    assert!(line["policy"].is_string(), "{line}");
    assert!(line["mandateId"].is_null(), "{line}");
    // The end of the mandate is nothing to the policy.
    withdraw_all(&w);
    add_item(&w, "Do more");
    mark(&w, "do-more", vec![]);
    w.supervisor.open_queued(PROJECT).await;
    w.until("the next one is pulled", || {
        let line = last_line(&w, "pull.opened");
        line["reason"].as_str().unwrap().contains("do-more")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_mandate_and_the_policy_share_the_day() {
    // A pulled tab uses up the mandate's day.
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    prepared(&w, 1).await;
    ready_item(&w);
    w.supervisor.open_queued(PROJECT).await;
    w.until("the item is pulled", || {
        !last_line(&w, "pull.opened").is_null()
    })
    .await;
    let said = propose(&w, "A", "Do A").await;
    assert_eq!(view(&w)["entries"], json!([]), "{said}");
    assert_eq!(w.supervisor.open_inbox(PROJECT).len(), 1, "{said}");

    // A tab under the mandate uses up the policy's.
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    prepared(&w, 5).await;
    propose(&w, "A", "Do A").await;
    w.until("the entry opens", || opened(&w) == 1).await;
    set_policy(&w, json!({"caps": {"perDay": 1}}));
    add_item(&w, "Do it");
    mark(&w, "do-it", vec![]);
    w.supervisor.open_queued(PROJECT).await;
    assert!(last_line(&w, "pull.opened").is_null(), "{}", w.dump());
    let root = w.repo().display().to_string();
    let last = w.supervisor.pull_view(PROJECT, &root)["waiting"].clone();
    assert_eq!(last["code"], "per-day", "{last}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mandate_opens_nothing_the_policy_excludes() {
    let w = World::new(quick());
    w.start_supervisor(json!({}));
    prepared(&w, 9).await;
    let policy = json!({"enabled": false, "excludeTags": ["by-hand"],
        "releases": {"frozen": ["1.0"]}});
    set_policy(&w, json!({"enabled": false, "excludeTags": ["by-hand"]}));
    add_item(&w, "Do it");
    mark(&w, "do-it", vec!["by-hand".into()]);
    let asked = |w: &World| w.supervisor.open_inbox(PROJECT).len();
    let said = propose(&w, "A", "Finish the item `do-it` today").await;
    assert_eq!(
        (view(&w)["entries"].clone(), asked(&w)),
        (json!([]), 1),
        "{said}"
    );
    // An item nobody marked: its release says it.
    add_item(&w, "Do more");
    propose(&w, "B", "Finish do-more").await;
    assert_eq!(entry(&w, "B")["approvedBy"], "supervisor");
    w.until("it opens", || opened(&w) == 1).await;
    set_policy(&w, policy);
    let said = propose(&w, "C", "Finish do-more").await;
    assert_eq!(asked(&w), 2, "{said}");
    // The name has to stand there as a word.
    propose(&w, "D", "Redo-it-all").await;
    assert_eq!(entry(&w, "D")["approvedBy"], "supervisor");
    w.until("it opens as well", || opened(&w) == 2).await;
    // Nobody knows what a policy excludes that cannot be read.
    let file = w.supervisor.dir(PROJECT).unwrap().join("pull-policy.json");
    std::fs::write(file, "{").unwrap();
    let said = propose(&w, "E", "Do A").await;
    assert_eq!(asked(&w), 3, "{said}");
}

/// A tab works, and it has the only place when the first message of a new tab
/// goes: that one waits.
async fn crowded() -> World {
    let mut all = quick();
    let busy = json!({"name": "busy", "match": "Go on", "steps": [{"hang": true}]});
    all["scripts"].as_array_mut().unwrap().push(busy);
    let w = World::new(all);
    w.start_supervisor(json!({}));
    w.tab("busy", "gated");
    w.turn("busy", "Go on");
    w.until("a tab works", || working(&w) == 1).await;
    let cap = w
        .supervisor
        .set_user_cap(PROJECT, Some(&json!(9)), Hand::User);
    cap.unwrap();
    let (s, token) = (w.supervisor.clone(), w.token.clone());
    w.supervisor.set_start_step(Box::new(move |step| {
        if step == "start.sending" {
            let limit = json!({"projectId": PROJECT, "action": "working", "limit": 1});
            s.queue_post(Some(&token), Hand::User, limit.to_string().as_bytes());
        }
    }));
    w
}

/// The tab of the user's click, whose first message still waits.
struct Unheard {
    session: String,
    branch: String,
    tree: PathBuf,
}

async fn unheard(w: &World) -> Unheard {
    assert_eq!(click(w, &card(w, "r1")).await.0, 200);
    w.until("the message waits", || {
        !w.followups.wakeups.list(Some(PROJECT), None).is_empty()
    })
    .await;
    let metas = w.metas();
    let meta = metas.iter().find(|m| m["tree"]["mode"] == "worktree");
    let meta = meta.unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    Unheard {
        session: text(&meta["marvinSessionId"]),
        branch: text(&meta["tree"]["branch"]),
        tree: text(&meta["tree"]["path"]).into(),
    }
}

/// Either way the opener ends with a card.
async fn looked_at(w: &World) {
    w.until("the user is asked", || {
        !w.supervisor.open_inbox(PROJECT).is_empty()
    })
    .await;
}

/// The message is dropped, and the opener has looked at its tab.
async fn dropped(w: &World) {
    act(w, "pause");
    w.engine.turns.cancel("busy", "user");
    looked_at(w).await;
}

/// The tab is whole and the user is asked, or nothing is left of it.
fn stays(w: &World, tab: &Unheard, whole: bool, what: &str) {
    let what = format!("{what}\n{}", w.dump());
    let n = usize::from(whole);
    assert_eq!(left(w)[..4], [1 + n, n, n, n], "{what}");
    assert_eq!(tab.tree.join("readme.txt").exists(), whole, "{what}");
    let open = w.supervisor.open_inbox(PROJECT);
    assert_eq!(open.len(), 1, "{what}");
    let said = open[0]["recommendation"]["text"].as_str().unwrap();
    assert_eq!(said.contains("was taken back"), !whole, "{said}");
}

/// What git ignores is work as well, unless the setup put it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ignored_file_keeps_the_tab() {
    for (what, whole) in [
        ("what the setup made", false),
        ("a database", true),
        ("another .env", true),
        ("a link to somewhere else", true),
    ] {
        let w = crowded().await;
        let repo = w.repo();
        std::fs::write(
            repo.join(".gitignore"),
            ".marvin/\n.env\ndata/\nnode_modules/\n",
        )
        .unwrap();
        git(&repo, &["commit", "-qam", "ignore"]);
        std::fs::write(repo.join(".env"), "COLOUR=blue\n").unwrap();
        std::fs::create_dir(repo.join("node_modules")).unwrap();
        std::fs::write(repo.join("node_modules/part.js"), "1\n").unwrap();
        let tab = unheard(&w).await;
        assert!(tab.tree.join(".env").is_file(), "copied");
        assert!(tab.tree.join("node_modules").is_symlink(), "linked");
        match what {
            "a database" => {
                std::fs::create_dir(tab.tree.join("data")).unwrap();
                std::fs::write(tab.tree.join("data/local.db"), "rows\n").unwrap();
            }
            "another .env" => std::fs::write(tab.tree.join(".env"), "COLOUR=pink\n").unwrap(),
            "a link to somewhere else" => {
                std::fs::remove_file(tab.tree.join("node_modules")).unwrap();
                std::os::unix::fs::symlink(
                    w.ground.root.join("home"),
                    tab.tree.join("node_modules"),
                )
                .unwrap();
            }
            _ => {}
        }
        dropped(&w).await;
        stays(&w, &tab, whole, what);
        assert!(repo.join("node_modules/part.js").exists() && repo.join(".env").exists());
    }
}

/// Git that cannot say whether there is work has not said that there is none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_git_that_fails_keeps_the_tab() {
    let w = crowded().await;
    let tab = unheard(&w).await;
    std::fs::write(tab.tree.join("mine.txt"), "work\n").unwrap();
    let index = git(&tab.tree, &["rev-parse", "--git-path", "index"]);
    std::fs::write(tab.tree.join(index), "no index\n").unwrap();
    dropped(&w).await;
    stays(&w, &tab, true, "a damaged index");
    assert!(tab.tree.join("mine.txt").exists());
}

/// The user writes to the tab in the moment its message is dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_of_the_user_that_is_being_started_keeps_the_tab() {
    let w = crowded().await;
    let tab = unheard(&w).await;
    let held = w.engine.hold_session(&tab.session).await;
    act(&w, "pause");
    w.engine.turns.cancel("busy", "user");
    w.until("the message is being started", || {
        let starting = w.followups.wakeups.places(PROJECT).0;
        starting.contains(&tab.session)
    })
    .await;
    // It is at the lock by then, and the user's message comes right after it.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let user = async {
        let _one = w.engine.hold_session(&tab.session).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let there = tab.tree.join("readme.txt").exists();
        w.begun(&tab.session);
        there
    };
    let let_go = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(held);
    };
    let (there, ()) = tokio::join!(user, let_go);
    assert!(there, "its folder went while it was being started");
    looked_at(&w).await;
    stays(&w, &tab, true, "the user's message");
}

/// The branch and the checkout stand where they were cut, or somebody was here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_of_any_kind_keeps_the_tab() {
    for what in ["a merge", "an empty commit", "one on the branch left"] {
        let w = crowded().await;
        let tab = unheard(&w).await;
        match what {
            "a merge" => {
                let repo = w.repo();
                std::fs::write(repo.join("more.txt"), "more\n").unwrap();
                git(&repo, &["add", "."]);
                git(&repo, &["commit", "-qm", "more"]);
                git(
                    &tab.tree,
                    &["merge", "-q", "--no-ff", "-m", "take it in", "main"],
                );
            }
            "an empty commit" => {
                git(&tab.tree, &["commit", "-q", "--allow-empty", "-m", "note"]);
            }
            _ => {
                std::fs::write(tab.tree.join("mine.txt"), "work\n").unwrap();
                git(&tab.tree, &["add", "."]);
                git(&tab.tree, &["commit", "-qm", "mine"]);
                git(&tab.tree, &["checkout", "-q", "--detach", "main"]);
            }
        }
        let tip = git(&w.repo(), &["rev-parse", &tab.branch]);
        dropped(&w).await;
        stays(&w, &tab, true, what);
        assert_eq!(git(&w.repo(), &["rev-parse", &tab.branch]), tip);
    }
}

/// A first message that waited and is not sent leaves no empty tab. Who asked
/// for the tab is told, and can have it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_whose_first_message_is_dropped_is_taken_back() {
    for (how, why) in [
        ("mandate-tab", "withdrawn"),
        ("mandate-queue", "withdrawn"),
        ("mandate-queue", "used"),
        ("click", "pause"),
        ("click", "stop-all"),
        ("click", "used"),
        ("queue", "pause"),
        ("pull", "pause"),
    ] {
        let w = crowded().await;
        match how {
            "click" => assert_eq!(click(&w, &card(&w, "r1")).await.0, 200),
            "queue" => {
                let entry = [brief("A", json!({}))];
                w.supervisor.approve_entries(PROJECT, &entry).unwrap();
                w.supervisor.open_queued(PROJECT).await;
            }
            "pull" => {
                ready_item(&w);
                w.supervisor.open_queued(PROJECT).await;
            }
            _ => mandated(&w, how).await,
        }
        let what = format!("{how}, {why}");
        let waits = || w.followups.wakeups.list(Some(PROJECT), None).len();
        w.until(&what, || waits() == 1 && left(&w)[1] == 1).await;
        w.until(&what, || !how.contains("queue") || opened(&w) == 1)
            .await;
        let tabs = w.metas().len() - 1;
        let tree = w.metas().iter().find_map(|m| {
            let path = m["tree"]["path"].as_str()?;
            Some(std::path::PathBuf::from(path))
        });
        let work = tree.unwrap().join("mine.txt");
        match why {
            "withdrawn" => withdraw_all(&w),
            "used" => {
                std::fs::write(&work, "work\n").unwrap();
                withdraw_all(&w);
                act(&w, "pause");
            }
            _ => act(&w, why),
        }
        w.engine.turns.cancel("busy", "user");
        w.until(&what, || waits() == 0 && working(&w) == 0).await;
        if why == "stop-all" {
            act(&w, "release");
        }
        // The engine's own pass, to its last act.
        w.until(&what, || {
            let asked = !w.supervisor.open_inbox(PROJECT).is_empty();
            w.says("start.abandoned", "") == 1
                && match how {
                    "pull" => {
                        let item = marvin_notes::backlog::get_backlog_item(&w.repo(), "do-it");
                        item.unwrap().status == marvin_notes::backlog::Status::Open
                    }
                    "queue" => entry(&w, "A")["status"] != "opened",
                    "mandate-queue" => {
                        entry(&w, "A")["status"] != "opened" && (asked || why == "used")
                    }
                    _ => asked,
                }
        })
        .await;
        let open = w.supervisor.open_inbox(PROJECT);
        let what = format!("{what}\n{}", w.dump());
        if why == "used" {
            assert!(work.exists());
            assert_eq!(w.metas().len(), tabs + 1);
            if how == "mandate-queue" {
                assert_eq!(entry(&w, "A")["status"], "failed", "{what}");
                assert_eq!(entry(&w, "A")["blocked"]["code"], "first-message-dropped");
                continue;
            }
            // The user's yes opens another one, and this one stays theirs.
            assert_eq!(open.len(), 1, "{what}");
            act(&w, "resume");
            assert_eq!(click(&w, &open[0]).await.0, 200, "{what}");
            w.until("the user's yes opens it", || first_messages(&w) == 1)
                .await;
            assert_eq!(w.metas().len(), tabs + 2);
            assert!(work.exists());
            continue;
        }
        assert_eq!(left(&w), [tabs, 0, 0, 0, 0, 0], "{what}");
        match how {
            "queue" | "mandate-queue" => {
                assert_eq!(entry(&w, "A")["status"], "queued", "{what}");
                assert_eq!(open.len(), usize::from(why == "withdrawn"), "{what}");
            }
            "pull" => {
                let item = marvin_notes::backlog::get_backlog_item(&w.repo(), "do-it").unwrap();
                assert_eq!(item.status, marvin_notes::backlog::Status::Open, "{what}");
            }
            _ => {
                assert_eq!(open.len(), 1, "{what}");
                let said = open[0]["recommendation"]["text"].as_str().unwrap();
                assert!(said.contains("the empty tab was taken back"), "{said}");
                if why == "pause" {
                    act(&w, "resume");
                }
                assert_eq!(click(&w, &open[0]).await.0, 200, "{what}");
                w.until("the user's yes opens it", || first_messages(&w) == 1)
                    .await;
            }
        }
    }
}
