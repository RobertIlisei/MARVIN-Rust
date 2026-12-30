//! The backlog pull (ADR-0139) on a real engine.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use engine_world::*;
use marvin_followups::machine::{Limits, Reading};
use marvin_notes::backlog::{self, AddInput, BacklogItem, Status, UpdateFields};
use marvin_supervisor::Loop;
use marvin_supervisor::pull::{Mark, choose};
use marvin_supervisor::{pull_policy, ready};
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

const BODY: &str = "Why: the counter is off by one.\nWhere: src/counter.rs:12\nEvidence: a run printed 9 for 10.\nHow to verify: the counter test.\nOut of scope: the display.";

/// Tabs that finish, one that fails when its item says so.
fn world() -> World {
    let w = World::new(scripts(json!([
        // The last one that matches is taken.
        {"name": "works", "match": "Work on the backlog item", "steps": [{"say": "Done."}, {"result": {}}]},
        {"name": "fails", "match": "FAILS", "steps": [{"say": "No."}, {"result": {"subtype": "error_during_execution", "is_error": true, "errors": ["no"]}}, {"exit": 1}]},
        {"name": "hangs", "match": "HANGS", "steps": [{"say": "Working."}, {"hang": true}]},
    ])));
    w.start_supervisor(json!({}));
    autonomous(&w);
    w.supervisor
        .set_user_cap(PROJECT, Some(&json!(9)), Hand::User)
        .unwrap();
    w
}

fn autonomous(w: &World) {
    act(
        w,
        json!({"action": "autonomy", "category": "nudges", "value": "autonomous"}),
    );
}

fn act(w: &World, body: Value) {
    let mut body = body;
    body["projectId"] = PROJECT.into();
    w.supervisor.apply_action(&body, Some(&w.token)).unwrap();
}

fn policy(extra: Value) -> Value {
    let mut p = json!({"enabled": true, "stage": "on", "caps": {"perDay": 5},
        "posture": {"model": "claude-sonnet-5", "permissionStrategy": "gated"}});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

fn post(w: &World, hand: Hand, body: Value) -> (u16, Value) {
    let mut body = body;
    body["projectId"] = PROJECT.into();
    let reply = w
        .supervisor
        .pull_post(Some(&w.token), hand, body.to_string().as_bytes());
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

fn root(w: &World) -> String {
    w.repo().display().to_string()
}

/// Past the route, so the runtime does not look beside a pass by hand.
fn try_set(w: &World, policy: Option<&Value>) -> Result<(), String> {
    w.supervisor
        .set_pull_policy(PROJECT, &root(w), policy)
        .map(drop)
}

fn set(w: &World, extra: Value) {
    try_set(w, Some(&policy(extra))).unwrap();
}

fn add(w: &World, title: &str, body: &str) -> String {
    let input = AddInput {
        title: title.into(),
        body: Some(body.into()),
        release: Some("1.0".into()),
        severity: Some("high".into()),
        ..AddInput::default()
    };
    backlog::add_backlog_item(&w.repo(), &input)
        .unwrap()
        .item
        .id
}

fn mark(w: &World, who: &str, id: &str) -> Result<(), String> {
    w.supervisor
        .mark_ready(
            PROJECT,
            &root(w),
            who,
            id,
            vec![],
            vec![],
            "groomed",
            &json!([]),
        )
        .map(drop)
        .map_err(|(_, why)| why)
}

fn ready_item(w: &World, title: &str) -> String {
    let id = add(w, title, BODY);
    mark(w, "owner", &id).unwrap();
    id
}

fn item(w: &World, id: &str) -> BacklogItem {
    backlog::get_backlog_item(&w.repo(), id).unwrap()
}

fn view(w: &World) -> Value {
    w.supervisor
        .pull_view(PROJECT, &w.repo().display().to_string())
}

fn waits(w: &World) -> String {
    view(w)["waiting"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn idle(w: &World) -> bool {
    w.engine.turns.live_in(PROJECT).is_empty()
}

async fn pass(w: &World) -> Vec<String> {
    let opened = w.supervisor.open_queued(PROJECT).await;
    w.until("the turns end", || idle(w) || w.dump().contains("HANGS"))
        .await;
    opened
}

fn marked(
    id: &str,
    severity: &str,
    release: &str,
    created: &str,
    tags: &[&str],
    needs: &[&str],
) -> (BacklogItem, Mark) {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join(".marvin/backlog");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(
        store.join(format!("{id}.md")),
        format!("---\nid: {id}\ntitle: {id}\nstatus: open\nseverity: {severity}\nrelease: {release}\ncreated: {created}\nupdated: {created}\n---\n\nx\n"),
    )
    .unwrap();
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect();
    let mark = Mark {
        tags: words(tags),
        needs: words(needs),
        ..Mark::default()
    };
    (backlog::get_backlog_item(dir.path(), id).unwrap(), mark)
}

#[test]
fn the_choice_is_the_same_for_the_same_backlog_and_policy() {
    let all = vec![
        marked(
            "old-low",
            "low",
            "1.0",
            "2026-01-01T00:00:00.000Z",
            &[],
            &[],
        ),
        marked(
            "new-high",
            "high",
            "2.0",
            "2026-03-01T00:00:00.000Z",
            &[],
            &[],
        ),
        marked(
            "old-high",
            "high",
            "2.0",
            "2026-02-01T00:00:00.000Z",
            &[],
            &[],
        ),
        marked(
            "b-same",
            "medium",
            "1.0",
            "2026-02-01T00:00:00.000Z",
            &[],
            &[],
        ),
        marked(
            "a-same",
            "medium",
            "1.0",
            "2026-02-01T00:00:00.000Z",
            &[],
            &[],
        ),
        marked(
            "gate",
            "high",
            "1.0",
            "2025-01-01T00:00:00.000Z",
            &["gate"],
            &[],
        ),
        marked(
            "lane",
            "high",
            "1.0",
            "2025-01-02T00:00:00.000Z",
            &[],
            &["lane"],
        ),
    ];
    let pick = |extra: Value, lines: &[&str], used: &[(&str, u64)]| -> Vec<String> {
        let policy = pull_policy::read(&policy(extra).to_string()).unwrap();
        let lines: BTreeSet<String> = lines.iter().map(|l| l.to_string()).collect();
        let used: BTreeMap<String, u64> = used.iter().map(|(n, c)| (n.to_string(), *c)).collect();
        let names = |all: &[(BacklogItem, Mark)]| -> Vec<String> {
            let may = choose(&policy, &lines, &used, all);
            may.iter().map(|(i, _)| i.id.clone()).collect()
        };
        let first = names(&all);
        // The order the store gives them in does not matter.
        let mut other = all.clone();
        other.reverse();
        assert_eq!(names(&other), first);
        first
    };
    assert_eq!(
        pick(json!({}), &[], &[]),
        [
            "gate", "lane", "old-high", "new-high", "a-same", "b-same", "old-low"
        ]
    );
    assert_eq!(
        pick(json!({"order": ["age"]}), &[], &[]),
        [
            "gate", "lane", "old-low", "a-same", "b-same", "old-high", "new-high"
        ]
    );
    assert_eq!(
        pick(
            json!({"order": ["release", "priority"], "releases": {"order": ["2.0", "1.0"]}}),
            &[],
            &[]
        ),
        [
            "new-high", "old-high", "gate", "lane", "a-same", "b-same", "old-low"
        ]
    );
    // An open release line goes first, and what touches the gate waits.
    let lines = json!({"releases": {"branches": {"1.0": "release/1.0"}, "holdTags": ["gate"]}});
    assert_eq!(
        pick(lines.clone(), &["1.0"], &[]),
        [
            "lane", "a-same", "b-same", "old-low", "old-high", "new-high"
        ]
    );
    assert_eq!(pick(lines, &[], &[])[0], "gate");
    assert_eq!(
        pick(json!({"releases": {"frozen": ["1.0"]}}), &[], &[]),
        ["old-high", "new-high"]
    );
    let needs = json!({"needs": {"lane": 1}, "excludeTags": ["gate"]});
    assert_eq!(pick(needs.clone(), &[], &[("lane", 1)])[0], "old-high");
    assert_eq!(pick(needs, &[], &[])[0], "lane");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_an_item_needs_before_it_is_ready() {
    let w = world();
    let root = w.repo().display().to_string();
    let put = |body: &str, edit: &dyn Fn(&mut UpdateFields)| {
        let id = add(&w, "Repair the counter", body);
        let mut fields = UpdateFields {
            body: Some(body.into()),
            release: Some("1.0".into()),
            blocked: Some(false),
            blocked_on: Some(String::new()),
            ..UpdateFields::default()
        };
        edit(&mut fields);
        backlog::update_backlog_item(&w.repo(), &id, &fields, 0).unwrap();
        item(&w, &id)
    };
    let why = |body: &str, edit: &dyn Fn(&mut UpdateFields)| {
        ready::check(&root, &put(body, edit), false)
            .err()
            .unwrap_or_default()
    };
    let same = |_: &mut UpdateFields| {};
    assert_eq!(why(BODY, &same), "");
    let headed = "## Why\nIt is wrong.\n## Where\n`src/counter.rs:12`\n## Evidence\nA run.\n## How to verify\n1. run\n2. look\n## Out of scope\nthe rest";
    assert_eq!(why(headed, &same), "");
    assert!(why("Repair it.", &same).contains("no brief"));
    assert!(
        why(
            &BODY.replace("Evidence: a run printed 9 for 10.", "Evidence:"),
            &same
        )
        .contains("evidence")
    );
    assert!(why(&BODY.replace(":12", ""), &same).contains("file:line"));
    assert!(why(BODY, &|f| f.release = Some(String::new())).contains("release"));
    assert!(why(BODY, &|f| f.blocked_on = Some("a person".into())).contains("waits on a person"));
    assert!(why(BODY, &|f| f.blocked = Some(true)).contains("blocked"));
    let list = format!("- [ ] the counter\n- [ ] the fence\n{BODY}");
    assert!(why(&list, &same).contains("list of 2 changes"));
    // Paths only the user may let a tab write to.
    for path in [
        "db/migrations/004.sql:1",
        ".github/workflows/ci.yml:3",
        ".env:1",
        "scripts/run.sh:9",
        "Dockerfile:2",
        "src/auth/login.rs:4",
    ] {
        let body = BODY.replace("src/counter.rs:12", path);
        assert!(why(&body, &same).contains("stays with the user"), "{path}");
        assert!(
            ready::check(&root, &put(&body, &same), true).is_ok(),
            "{path}"
        );
    }
    // Another item blocks until it is done.
    let first = add(&w, "Paint the old fence", BODY);
    let on = |f: &mut UpdateFields| f.blocked_on = Some(first.clone());
    assert!(why(BODY, &on).contains("waits on"));
    backlog::resolve_backlog_item(&w.repo(), &first, Status::Done, None).unwrap();
    assert_eq!(why(BODY, &on), "");
    // A brief in a file counts once it is committed.
    let named = "Brief: docs/brief.md";
    assert!(why(named, &same).contains("cannot be used"));
    std::fs::create_dir_all(w.repo().join("docs")).unwrap();
    std::fs::write(w.repo().join("docs/brief.md"), "Repair the counter.\n").unwrap();
    assert!(why(named, &same).contains("cannot be used"));
    git(&w.repo(), &["add", "docs"]);
    git(&w.repo(), &["commit", "-qm", "brief"]);
    assert_eq!(why(named, &same), "");
    std::fs::write(w.repo().join("docs/brief.md"), "Something else.\n").unwrap();
    assert!(why(named, &same).contains("cannot be used"));
    std::fs::write(w.ground.root.join("outside.md"), "x\n").unwrap();
    assert!(why("Brief: ../outside.md", &same).contains("cannot be used"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pull_opens_one_tab_and_writes_the_claim_itself() {
    let w = world();
    set(&w, json!({}));
    let id = ready_item(&w, "Repair the counter");
    assert!(item(&w, &id).ready);
    assert_eq!(pass(&w).await, std::slice::from_ref(&id));
    assert_eq!(w.metas().len(), 1, "{}", w.dump());
    let meta = &w.metas()[0];
    let session = meta["marvinSessionId"].as_str().unwrap();
    assert_eq!(meta["tree"]["mode"], "worktree");
    assert_eq!(meta["posture"]["permissionStrategy"], "gated");
    assert_eq!(meta["pulledItem"], id.as_str());
    assert_eq!(
        w.supervisor.state(PROJECT)["delegation"][session],
        "observe"
    );
    let read = item(&w, &id);
    assert_eq!(read.status, Status::Doing);
    assert_eq!([&read.claimed_by, &read.claimed_via], [session, "pull"]);
    assert_eq!(
        read.claimed_branch,
        meta["tree"]["branch"].as_str().unwrap()
    );
    let digest = view(&w)["digest"].clone();
    let ledger = w.ledger();
    let line = ledger
        .iter()
        .find(|l| l["verb"] == "pull.opened" && l["decision"] == "act")
        .unwrap();
    assert_eq!(
        (&line["policy"], &line["id"]),
        (&digest, &json!(read.claimed_ledger))
    );
    let file = w.engine.data.session_file(PROJECT, session).unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    let first: Value = text
        .lines()
        .find(|l| l.contains("\"turn.user\""))
        .map(|l| serde_json::from_str(l).unwrap())
        .unwrap();
    assert_eq!(
        (&first["author"], &first["supervisor"]["origin"]),
        (&json!("supervisor"), &json!("pull"))
    );
    let said = first.to_string();
    assert!(
        said.contains(&format!("Fixes-Backlog: {id}"))
            && said.contains("the counter is off by one")
    );
    assert!(!said.contains("The user confirmed opening"), "{said}");
    // Nothing is left to pull, and the item has its one tab.
    assert!(pass(&w).await.is_empty());
    assert_eq!((w.metas().len(), waits(&w)), (1, "none".to_string()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_policy_the_user_set_nothing_is_pulled() {
    let w = world();
    let id = add(&w, "Repair the counter", BODY);
    assert!(mark(&w, "owner", &id).is_err());
    let file = w.supervisor.dir(PROJECT).unwrap().join("pull-policy.json");
    // A file nobody approved.
    std::fs::write(&file, policy(json!({})).to_string()).unwrap();
    assert!(mark(&w, "owner", &id).is_err());
    assert!(pass(&w).await.is_empty());
    try_set(&w, None).unwrap();
    mark(&w, "owner", &id).unwrap();
    // One word more, and it is not the approved one.
    std::fs::write(&file, policy(json!({"caps": {"perDay": 50}})).to_string()).unwrap();
    assert!(pass(&w).await.is_empty());
    assert_eq!(waits(&w), "policy");
    std::fs::write(&file, r#"{"enabled": true, "perDya": 3}"#).unwrap();
    assert!(try_set(&w, None).unwrap_err().contains("perDya"));
    assert!(pass(&w).await.is_empty());
    // The project's own file, by a link.
    let own = w.repo().join("pull-policy.json");
    std::fs::write(&own, policy(json!({})).to_string()).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&own, &file).unwrap();
    assert!(try_set(&w, None).is_err());
    assert!(pass(&w).await.is_empty());
    std::fs::remove_file(&file).unwrap();
    assert!(pass(&w).await.is_empty());
    assert!(w.metas().is_empty());
    set(&w, json!({}));
    assert_eq!(pass(&w).await, [id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn in_shadow_the_pull_is_a_card_and_the_click_opens_it() {
    for shadow_of in ["policy", "supervisor"] {
        let w = world();
        if shadow_of == "policy" {
            set(&w, json!({"stage": "shadow"}));
        } else {
            act(
                &w,
                json!({"action": "autonomy", "category": "nudges", "value": "shadow"}),
            );
            set(&w, json!({}));
        }
        let id = ready_item(&w, "Repair the counter");
        for _ in 0..3 {
            assert!(pass(&w).await.is_empty());
        }
        assert!(w.metas().is_empty());
        assert_eq!(item(&w, &id).status, Status::Open);
        assert_eq!(w.says("pull.proposed", "shadow"), 1, "{}", w.dump());
        let cards = w.supervisor.open_inbox(PROJECT);
        assert_eq!(cards.len(), 1);
        let shown = &cards[0]["newTab"];
        w.is_a_tab_card(shown);
        assert_eq!(shown["requestedBy"], json!({"kind": "backlog", "ref": id}));
        assert_eq!(shown["delegation"], cards[0]["act"]["delegation"]);
        // "Nothing wider" and "not known" do not look the same.
        assert_eq!(shown["wider"], json!([]));
        assert_eq!(
            shown["notCompared"],
            "No open tab is known to be yours, so it could not be compared"
        );
        w.approve("new-tab").await;
        w.until("the turn ends", || idle(&w)).await;
        assert_eq!(w.metas().len(), 1);
        let read = item(&w, &id);
        assert_eq!(
            (read.status, read.claimed_via.as_str()),
            (Status::Doing, "pull")
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pulls_card_is_compared_with_the_users_tab() {
    for (strategy, wider) in [
        ("gated", json!([])),
        ("auto", json!(["permissionStrategy"])),
    ] {
        let w = world();
        w.tab("own", "gated");
        w.begun("own");
        set(
            &w,
            json!({"stage": "shadow", "posture": {"permissionStrategy": strategy}}),
        );
        ready_item(&w, "Repair the counter");
        assert!(pass(&w).await.is_empty());
        let cards = w.supervisor.open_inbox(PROJECT);
        let shown = &cards[0]["newTab"];
        w.is_a_tab_card(shown);
        assert_eq!(
            (&shown["wider"], &shown["notCompared"]),
            (&wider, &Value::Null)
        );
    }
}

/// Settings that cannot be read are not settings with nothing wider.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pulls_card_says_that_its_settings_could_not_be_compared() {
    let w = world();
    let strange = json!({"model": "claude-opus-5-5", "permissionStrategy": "gated",
        "thinkingMode": "strange", "mode": "agent"});
    w.tab_with("own", "gated", &[("posture", Some(strange))]);
    w.begun("own");
    set(&w, json!({"stage": "shadow"}));
    ready_item(&w, "Repair the counter");
    assert!(pass(&w).await.is_empty());
    let cards = w.supervisor.open_inbox(PROJECT);
    let shown = &cards[0]["newTab"];
    w.is_a_tab_card(shown);
    assert_eq!(shown["wider"], json!([]));
    let why = shown["notCompared"].as_str().unwrap();
    assert!(
        why.starts_with("Its settings could not be compared: thinkingMode must be one of"),
        "{why}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_caps_and_every_kind_of_stop_end_the_pull() {
    let w = world();
    set(&w, json!({"caps": {"perDay": 1}}));
    let all = [
        ready_item(&w, "Repair the counter"),
        ready_item(&w, "Paint the old fence"),
    ];
    act(&w, json!({"action": "stop-all"}));
    assert!(pass(&w).await.is_empty());
    act(&w, json!({"action": "release"}));
    act(&w, json!({"action": "pause"}));
    assert!(pass(&w).await.is_empty());
    act(&w, json!({"action": "resume"}));
    w.supervisor.pull_off(PROJECT, "external").unwrap();
    assert!(pass(&w).await.is_empty());
    assert_eq!(
        (waits(&w).as_str(), &view(&w)["stage"]),
        ("", &json!("off"))
    );
    assert!(w.metas().is_empty());
    try_set(&w, None).unwrap();
    assert_eq!(pass(&w).await.len(), 1);
    assert_eq!((waits(&w).as_str(), w.metas().len()), ("per-day", 1));
    // The next day.
    w.ahead
        .0
        .fetch_add(24 * 3600 * 1000, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(pass(&w).await.len(), 1);
    assert!(all.iter().all(|id| item(&w, id).status == Status::Doing));
    // The user's own caps hold it as they hold the queue.
    let third = ready_item(&w, "Clean the gutter");
    w.ahead
        .0
        .fetch_add(24 * 3600 * 1000, std::sync::atomic::Ordering::SeqCst);
    w.supervisor
        .set_user_cap(PROJECT, Some(&json!(2)), Hand::User)
        .unwrap();
    assert!(pass(&w).await.is_empty());
    assert_eq!(waits(&w), "cap");
    assert_eq!(item(&w, &third).status, Status::Open);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn outside_its_hours_nothing_is_pulled() {
    let w = world();
    set(&w, json!({}));
    ready_item(&w, "Repair the counter");
    let mut waited = 0;
    // It is always one half of the day and never the other.
    for hours in [
        json!({"from": "00:00", "to": "12:00"}),
        json!({"from": "12:00", "to": "00:00"}),
    ] {
        set(&w, json!({"hours": [hours]}));
        if pass(&w).await.is_empty() {
            assert_eq!(waits(&w), "hours");
            assert!(view(&w)["opensInMinutes"].as_u64().unwrap() > 0);
            waited += 1;
        }
    }
    assert_eq!((waited, w.metas().len()), (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_machine_under_pressure_pulls_nothing() {
    let w = world();
    let calm = Reading {
        load: 1.0,
        cores: 8.0,
        free_memory_pct: 60.0,
        swap_gb: 0.0,
        free_disk_gb: 100.0,
    };
    let now = std::sync::Arc::new(std::sync::Mutex::new(None));
    let probe = now.clone();
    let machine = &w.followups.machine;
    machine.set_reader(move || *probe.lock().unwrap());
    set(
        &w,
        json!({"host": {"maxLoad": 8, "minFreeMemoryPct": 30, "maxSwapMb": 100}}),
    );
    let id = ready_item(&w, "Repair the counter");
    for bad in [
        None,
        Some(Reading { load: 9.0, ..calm }),
        Some(Reading {
            free_memory_pct: 10.0,
            ..calm
        }),
        Some(Reading {
            swap_gb: 0.11,
            ..calm
        }),
    ] {
        *now.lock().unwrap() = bad;
        assert!(pass(&w).await.is_empty());
        assert_eq!(waits(&w), "host");
    }
    *now.lock().unwrap() = Some(calm);
    // The user's own limits for the Mac hold it as well.
    let limits = |v: Value| machine.set_limits(&Limits::read(&v).unwrap()).unwrap();
    limits(json!({"minFreeMemoryPct": 70}));
    assert!(pass(&w).await.is_empty());
    assert_eq!(waits(&w), "machine");
    limits(json!({}));
    assert_eq!(pass(&w).await, [id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_policy_lowers_the_disk_floor() {
    let w = World::with_env(
        scripts(json!([])),
        &[("MARVIN_WORKTREE_MIN_FREE_GB", "1000000")],
    );
    w.start_supervisor(json!({}));
    autonomous(&w);
    set(&w, json!({"host": {"minFreeDiskGb": 0}}));
    ready_item(&w, "Repair the counter");
    assert!(pass(&w).await.is_empty());
    assert_eq!((waits(&w).as_str(), w.metas().len()), ("disk", 0));
    // One may ask for more.
    let w = world();
    set(&w, json!({"host": {"minFreeDiskGb": 1_000_000}}));
    ready_item(&w, "Repair the counter");
    assert!(pass(&w).await.is_empty());
    assert_eq!(waits(&w), "disk");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_tab_gives_its_item_back() {
    let w = world();
    set(&w, json!({}));
    let id = add(&w, "Repair the counter", &format!("{BODY}\nFAILS"));
    mark(&w, "owner", &id).unwrap();
    let released = |w: &World| {
        let read = item(w, &id);
        read.status == Status::Open && !read.ready && read.claimed_by.is_empty()
    };
    for n in 1..=2 {
        assert_eq!(pass(&w).await, std::slice::from_ref(&id));
        // The next pass sees how the turn ended, and pulls nothing: a mark is
        // good for one tab.
        assert!(pass(&w).await.is_empty());
        assert!(released(&w), "{}", w.dump());
        assert_eq!(w.says("pull.released", "unfinished"), n);
        assert!(item(&w, &id).body.contains("\u{2014} its turn failed"));
        // After two tabs only the user may.
        assert_eq!(mark(&w, "supervisor", &id).is_ok(), n < 2);
        mark(&w, "owner", &id).unwrap();
    }
    assert_eq!(w.metas().len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_closed_tab_leaves_an_open_item_unless_its_work_is_merged() {
    let w = world();
    // Before the claims below, whose age is compared by the second.
    let earlier = "2020-01-01T00:00:00Z";
    let dated = Command::new("git")
        .args(["commit", "-q", "--amend", "--no-edit"])
        .env("GIT_AUTHOR_DATE", earlier)
        .env("GIT_COMMITTER_DATE", earlier)
        .current_dir(w.repo())
        .status();
    assert!(dated.unwrap().success());
    set(&w, json!({}));
    let close = async |session: &str| close_tab(&w, session).await;
    let id = ready_item(&w, "Repair the counter");
    assert_eq!(pass(&w).await, std::slice::from_ref(&id));
    let session = item(&w, &id).claimed_by;
    close(&session).await;
    pass(&w).await;
    assert_eq!(item(&w, &id).status, Status::Open);
    assert!(item(&w, &id).ready_reason.contains("not merged"));

    let other = ready_item(&w, "Paint the old fence");
    assert_eq!(pass(&w).await, std::slice::from_ref(&other));
    let read = item(&w, &other);
    let meta = w
        .metas()
        .into_iter()
        .find(|m| m["marvinSessionId"] == read.claimed_by.as_str())
        .unwrap();
    let tree = Path::new(meta["tree"]["path"].as_str().unwrap()).to_path_buf();
    std::fs::write(tree.join("fence.txt"), "green\n").unwrap();
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-qm", "paint"]);
    git(
        &w.repo(),
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "merge",
            &read.claimed_branch,
        ],
    );
    pass(&w).await;
    close(&read.claimed_by).await;
    pass(&w).await;
    // No commit names it, so nobody but a person or the supervisor closes it.
    assert_eq!(item(&w, &other).status, Status::Doing);
    assert_eq!(w.says("pull.merged", "merged"), 1);
    let verbs = w.verbs();
    let old = git(&w.repo(), &["rev-list", "--max-parents=0", "HEAD"]);
    for bad in ["0123456789", "--all", old.as_str()] {
        let said = verbs
            .call("resolve_item", &json!({"id": other, "commit": bad}))
            .await;
        assert!(said.starts_with("Refused"), "{bad}: {said}");
    }
    assert_eq!(item(&w, &other).status, Status::Doing);
    let head = git(&w.repo(), &["rev-parse", "HEAD"]);
    let said = verbs
        .call("resolve_item", &json!({"id": other, "commit": head}))
        .await;
    assert_eq!(item(&w, &other).status, Status::Done, "{said}");
    // One no tab was pulled for is not the supervisor's to close.
    let said = verbs
        .call("resolve_item", &json!({"id": id, "commit": head}))
        .await;
    assert!(said.starts_with("Refused"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pulled_tab_is_told_the_standing_text_or_is_not_started() {
    let w = world();
    set(&w, json!({}));
    let id = ready_item(&w, "Repair the counter");
    let rules = |text: &str| {
        std::fs::write(w.repo().join("rules.md"), text).unwrap();
        git(&w.repo(), &["add", "rules.md"]);
        git(&w.repo(), &["commit", "-qm", "rules"]);
    };
    let approve = || {
        let shown = w
            .supervisor
            .templates_view(PROJECT, &root(&w), Some("rules.md"));
        let digest = shown["shown"]["digest"].as_str().unwrap();
        w.supervisor
            .approve_text(PROJECT, &root(&w), "rules", "rules.md", "standing", digest)
            .unwrap();
    };
    rules("Small commits.\n");
    approve();
    rules("Other rules.\n");
    assert!(pass(&w).await.is_empty());
    assert_eq!((waits(&w).as_str(), w.metas().len()), ("templates", 0));
    approve();
    assert_eq!(pass(&w).await, std::slice::from_ref(&id));
    let file = w
        .engine
        .data
        .session_file(PROJECT, &item(&w, &id).claimed_by);
    let text = std::fs::read_to_string(file.unwrap()).unwrap();
    assert!(text.contains("Other rules.") && !text.contains("Small commits."));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_item_changed_after_its_mark_is_never_started() {
    let w = world();
    set(&w, json!({}));
    let id = ready_item(&w, "Repair the counter");
    // As a tab with a shell would: the text is another one, the word stays.
    let file = w.repo().join(format!(".marvin/backlog/{id}.md"));
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("off by one", "off by two")).unwrap();
    assert!(item(&w, &id).ready);
    // And one that nobody marked says that it is ready.
    let other = add(&w, "Paint the old fence", BODY);
    let forged = w.repo().join(format!(".marvin/backlog/{other}.md"));
    let text = std::fs::read_to_string(&forged).unwrap();
    std::fs::write(
        &forged,
        text.replace("status: open\n", "status: open\nready: true\n"),
    )
    .unwrap();
    assert!(item(&w, &other).ready);
    assert!(pass(&w).await.is_empty());
    assert!(w.metas().is_empty());
    assert!(!item(&w, &id).ready);
    assert_eq!(w.says("pull.unready", "unready"), 1);
    assert_eq!(w.actors("pull.unready"), ["runtime"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_that_is_refused_waits_and_keeps_the_mark() {
    let w = world();
    set(&w, json!({}));
    let id = ready_item(&w, "Repair the counter");
    // No worktree can be made.
    let trees = w.repo().join(".marvin/worktrees");
    let _ = std::fs::remove_dir_all(&trees);
    std::fs::write(&trees, "in the way").unwrap();
    assert!(pass(&w).await.is_empty());
    assert_eq!(
        w.ledger()
            .iter()
            .filter(|l| l["verb"] == "pull.refused")
            .count(),
        1
    );
    let read = item(&w, &id);
    assert_eq!((read.status, w.metas().len()), (Status::Open, 0));
    assert!(read.ready && !read.body.contains("> note"));
    std::fs::remove_file(&trees).unwrap();
    // Not at once.
    assert!(pass(&w).await.is_empty());
    w.ahead
        .0
        .fetch_add(11 * 60 * 1000, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(pass(&w).await, [id]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_supervisor_marks_with_grounds_and_only_as_the_policy_says() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({"charter": CHARTER}));
    set(&w, json!({"stage": "shadow"}));
    let id = add(&w, "Repair the counter", BODY);
    let verbs = w.verbs();
    let said = async |args: Value| verbs.call("mark_ready", &args).await;
    let bare = json!({"id": id, "reason": "groomed", "grounds": []});
    assert!(said(bare).await.starts_with("Refused"));
    let made_up = json!({"id": id, "reason": "groomed", "grounds": [{"kind": "charter", "ref": "never said by anyone"}]});
    assert!(said(made_up).await.starts_with("Refused"));
    assert!(!item(&w, &id).ready);
    let good = json!({"id": id, "reason": "groomed", "grounds": cited(), "tags": ["small"]});
    let answer = said(good.clone()).await;
    assert!(item(&w, &id).ready, "{answer}");
    assert_eq!(view(&w)["marks"][&id]["by"], "supervisor");
    assert_eq!(w.says("pull.ready", "ready"), 1);
    // Anyone with the token takes a mark back; only the user sets one.
    assert_eq!(
        post(&w, Hand::External, json!({"action": "unready", "id": id})).0,
        200
    );
    assert!(!item(&w, &id).ready);
    assert_eq!(
        post(&w, Hand::External, json!({"action": "ready", "id": id})).0,
        403
    );
    set(&w, json!({"stage": "shadow", "readyBy": ["owner"]}));
    assert!(said(good).await.starts_with("Refused"));
    assert!(!item(&w, &id).ready);
    mark(&w, "owner", &id).unwrap();
    assert_eq!(w.actors("pull.ready"), ["supervisor", "user"]);
    assert_eq!(w.actors("pull.unready"), ["external"]);
    assert_eq!(w.actors("pull.policy"), ["user", "user"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_that_cannot_be_read_pulls_nothing() {
    let w = world();
    set(&w, json!({}));
    let id = ready_item(&w, "Repair the counter");
    let file = w.supervisor.dir(PROJECT).unwrap().join("pulls.json");
    let good = std::fs::read_to_string(&file).unwrap();
    for bad in [
        "{",
        r#"{"marks": {}, "rows": [7], "backOff": {}}"#,
        r#"{"marks": {"x": 7}, "rows": [], "backOff": {}}"#,
        r#"{"marks": {}, "rows": [], "backOff": {"x": 7}}"#,
    ] {
        std::fs::write(&file, bad).unwrap();
        assert!(pass(&w).await.is_empty());
        assert!(mark(&w, "owner", &id).is_err());
        assert_eq!((&view(&w)["stage"], w.metas().len()), (&json!("off"), 0));
        assert!(view(&w)["error"].is_string(), "{bad}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), bad);
    }
    std::fs::write(&file, good).unwrap();
    assert_eq!(pass(&w).await, [id]);
}

/// The runtime itself, not a pass by hand: a mark starts a tab, and the end of
/// its turn starts the next.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_pull_runs_by_itself() {
    let w = world();
    w.runtime.ensure();
    let queue = json!({"projectId": PROJECT, "action": "working", "limit": 1}).to_string();
    w.supervisor
        .queue_post(Some(&w.token), Hand::User, queue.as_bytes());
    set(&w, json!({}));
    let all = [
        ready_item(&w, "Repair the counter"),
        ready_item(&w, "Paint the old fence"),
    ];
    w.until("both have a tab", || w.metas().len() == 2).await;
    assert!(all.iter().all(|id| item(&w, id).status == Status::Doing));
}
