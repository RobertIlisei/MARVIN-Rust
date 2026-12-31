//! The emergency stop (ADR-0151): it ends what runs, nothing starts while it
//! holds, it survives a restart, and only the user's release ends it. What a
//! stop does to a merge pass is in `port_merge.rs`.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine_world::*;
use marvin_files::routes::Query;
use marvin_followups::jobs::JobContext;
use marvin_supervisor::Loop;
use marvin_supervisor::perform::{Act, Hands, Perform};
use marvin_supervisor::runtime::Runtime;
use marvin_supervisor::send::Message;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

const OVER: Duration = Duration::from_secs(5);
const CODE: &str = "emergency-stop";

fn act(w: &World, body: Value) -> Result<Value, (u16, String)> {
    let mut body = body;
    body["projectId"] = PROJECT.into();
    w.supervisor.apply_action(&body, Some(&w.token))
}

fn stop(w: &World) {
    act(w, json!({"action": "stop-all"})).unwrap();
}

fn release(w: &World) {
    act(w, json!({"action": "release"})).unwrap();
}

fn flag(w: &World) -> PathBuf {
    w.supervisor.dir(PROJECT).unwrap().join("stop.json")
}

fn status(w: &World) -> Value {
    w.supervisor.status(&w.supervisor.state(PROJECT))
}

/// The model programs this world runs in `folder`.
fn programs_in(folder: &Path) -> Vec<String> {
    let out = std::process::Command::new("/usr/sbin/lsof")
        .args(["-a", "-d", "cwd", "-c", "fake-claude", "-F", "pn"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut pid = "";
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p;
        } else if line
            .strip_prefix('n')
            .is_some_and(|n| Path::new(n) == folder)
        {
            found.push(pid.to_string());
        }
    }
    found
}

/// What the model programs wrote down.
fn log(w: &World) -> String {
    std::fs::read_dir(w.ground.root.join("log"))
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect()
}

/// How many wakes ran a turn.
fn wakes(w: &World) -> usize {
    let ledger = w.ledger();
    let start = |l: &&Value| l["kind"] == "wake" && l["verb"] == "start";
    ledger.iter().filter(start).count()
}

async fn write_to_it(w: &World, text: &str) -> Value {
    let body = json!({"projectId": PROJECT, "text": text}).to_string();
    let reply = w
        .supervisor
        .message_post(Some(&w.token), Hand::User, body.as_bytes());
    assert_eq!(reply.status, 200, "{}", w.dump());
    serde_json::from_slice(&reply.body).unwrap()
}

/// A wake that answers the message `match`es.
fn answering(name: &str, text: &str) -> Value {
    json!({"name": name, "match": text, "steps": [
        supervise("r1", "reply", json!({"text": "Here is my answer."}), true),
        {"say": "Done."}, {"result": {}}]})
}

fn brief(id: &str, text: &str) -> Value {
    json!({"id": id, "title": format!("Brief {id}"), "brief": text, "wider": [],
        "posture": {"model": "claude-sonnet-5", "advisorModel": null, "thinkingMode": "medium",
            "permissionStrategy": "gated", "mode": "agent", "personality": "marvin"}})
}

fn entry(w: &World) -> Value {
    w.supervisor.read_queue(PROJECT)["entries"][0].clone()
}

/// A command that ignores the polite end, with a child that does too.
fn stubborn(child: &Path) -> String {
    format!(
        "trap '' TERM; /bin/sh -c 'trap \"\" TERM; echo $$ > {}; sleep 60' & sleep 60",
        child.display()
    )
}

fn runs(pid: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

/// A killed program is there until the system has taken it away, so this
/// waits, but not longer than a stop may take.
async fn gone(pid: &str, since: Instant) {
    while runs(pid) {
        assert!(since.elapsed() < OVER, "{pid} still runs");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_missing_flag_is_no_stop_and_one_that_cannot_be_read_is() {
    let w = World::new(scripts(json!([])));
    assert!(w.supervisor.stopped(PROJECT).is_none());
    w.start_supervisor(json!({}));
    assert!(w.supervisor.stopped(PROJECT).is_none());
    assert!(!w.supervisor.halt(PROJECT).aborted());
    for broken in ["", "{", "[]", "{}", "{\"at\": 7}"] {
        std::fs::write(flag(&w), broken).unwrap();
        assert!(w.supervisor.stopped(PROJECT).is_some(), "{broken:?}");
        assert!(w.supervisor.halt(PROJECT).aborted(), "{broken:?}");
        assert!(status(&w)["stop"].is_object(), "{broken:?}");
        release(&w);
        assert!(w.supervisor.stopped(PROJECT).is_none(), "{broken:?}");
    }
    stop(&w);
    std::fs::set_permissions(flag(&w), std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(w.supervisor.stopped(PROJECT).is_some());
    // A name that leaves the data folder has no flag to look at.
    assert!(w.supervisor.stopped("../elsewhere").is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_is_private_survives_a_restart_and_keeps_who_was_first() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    act(&w, json!({"action": "stop-all", "by": "night watch"})).unwrap();
    let mode = std::fs::metadata(flag(&w)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let first = status(&w)["stop"].clone();
    stop(&w);
    let second = status(&w)["stop"].clone();
    assert_eq!(second["by"], "night watch");
    assert_eq!(second["at"], first["at"]);

    let (again, _runtime) =
        Runtime::assemble(w.followups.clone(), Arc::new(Wakes(w.ground.clone())));
    assert!(again.stopped(PROJECT).is_some());
    assert!(again.halt(PROJECT).aborted());
    assert_eq!(again.state(PROJECT)["mode"], "shadow", "the mode stays");
    let body = json!({"projectId": PROJECT, "action": "release"});
    again.apply_action(&body, Some(&w.token)).unwrap();
    assert!(again.stopped(PROJECT).is_none());
    assert_eq!((w.says("stop-all", CODE), w.says("release", CODE)), (2, 1));
    assert_eq!(
        again.apply_action(&body, Some(&w.token)).unwrap_err().0,
        409
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_flag_that_cannot_be_written_still_stops_and_says_so() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let dir = w.supervisor.dir(PROJECT).unwrap();
    // `ensure_dir` would open the folder again, so its place is taken.
    let aside = dir.with_extension("aside");
    std::fs::rename(&dir, &aside).unwrap();
    std::fs::write(&dir, "in the way").unwrap();
    let (code, why) = act(&w, json!({"action": "stop-all"})).unwrap_err();
    assert_eq!(code, 500);
    assert!(why.contains("will not survive a restart"), "{why}");
    assert!(w.supervisor.halt(PROJECT).aborted());
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&aside, &dir).unwrap();
    assert!(w.supervisor.stopped(PROJECT).is_some());
    release(&w);
    assert!(w.supervisor.stopped(PROJECT).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_holder_of_the_token_stops_and_no_verb_releases() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let post = |token: Option<&str>, action: &str| {
        let body = json!({"projectId": PROJECT, "action": action}).to_string();
        w.supervisor
            .status_post(token, Hand::User, body.as_bytes())
            .status
    };
    for token in [None, Some(""), Some("0000")] {
        assert_eq!(post(token, "stop-all"), 403);
    }
    assert!(w.supervisor.stopped(PROJECT).is_none());
    let verbs = w.verbs();
    let names = [
        "release",
        "release_stop",
        "release-all",
        "stop-all",
        "resume",
    ];
    for name in names {
        let said = verbs.call(name, &json!({"projectId": PROJECT})).await;
        assert!(said.contains("not a verb"), "{said}");
    }
    assert_eq!(post(Some(&w.token), "stop-all"), 200);
    for token in [None, Some(""), Some("0000")] {
        assert_eq!(post(token, "release"), 403);
    }
    for name in names {
        verbs.call(name, &json!({"projectId": PROJECT})).await;
    }
    // What starts it by another name does not lift the stop either.
    for action in ["start", "resume", "wakeNow", "pause", "kill", "stop"] {
        let _ = act(&w, json!({"action": action}));
        assert!(w.supervisor.stopped(PROJECT).is_some(), "{action}");
    }
    let external = |action: &str| {
        let body = json!({"projectId": PROJECT, "action": action, "by": "user"}).to_string();
        w.supervisor
            .status_post(Some(&w.token), Hand::External, body.as_bytes())
            .status
    };
    assert_eq!(external("release"), 403, "another program does not lift it");
    assert!(w.supervisor.stopped(PROJECT).is_some());
    assert_eq!(post(Some(&w.token), "release"), 200);
    assert!(w.supervisor.stopped(PROJECT).is_none());
    assert_eq!(external("stop-all"), 200, "but it may stop");
    let shown = status(&w)["stop"].clone();
    assert_eq!(shown["by"], "external (user)");
    release(&w);
    assert!(w.supervisor.stopped(PROJECT).is_none());

    // A tab reaches neither the route nor the flag.
    let env = marvin_policy::PolicyEnv {
        home: "/h".into(),
        cwd: "/h/p".into(),
        sidecar_port: "3999".into(),
        data_dir: "/h/.marvin".into(),
    };
    for (tool, input) in [
        (
            "Bash",
            json!({"command": "curl -X POST http://127.0.0.1:3999/api/supervisor -d '{\"action\":\"release\"}'"}),
        ),
        (
            "Bash",
            json!({"command": "rm /h/.marvin/supervisor/p/stop.json"}),
        ),
        (
            "Write",
            json!({"file_path": "/h/.marvin/supervisor/p/stop.json", "content": ""}),
        ),
    ] {
        let denied =
            marvin_policy::supervisor_boundary::supervisor_boundary_denial(&env, tool, &input);
        assert!(denied.is_some(), "{tool} {input}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_starts_while_it_is_on() {
    let w = World::new(scripts(json!([
        answering("wake", "# Wake —"),
        {"name": "brief", "match": "Do ", "steps": [{"say": "Done."}, {"result": {}}]},
    ])));
    delegated(&w);
    let marker = w.ground.root.join("guard-ran");
    let guard = format!("touch {}", marker.display());
    w.guard(&guard);
    let verbs = w.verbs();
    stop(&w);
    w.supervisor
        .approve_entries(PROJECT, &[brief("A", "Do A")])
        .unwrap();

    assert!(w.supervisor.open_queued(PROJECT).await.is_empty());
    for (verb, args) in [
        ("sessions", json!({})),
        (
            "send",
            json!({"marvinSessionId": "tab", "message": "go on", "grounds": cited()}),
        ),
        ("cancel", json!({"marvinSessionId": "tab", "reason": "x"})),
        ("lower_cap", json!({"to": 1, "reason": "load"})),
        ("post_notice", json!({"text": "hello", "grounds": cited()})),
        ("reply", json!({"text": "hello"})),
        ("worktrees", json!({"op": "sweep"})),
    ] {
        let said = verbs.call(verb, &args).await;
        assert!(said.contains("emergency stop"), "{verb}: {said}");
        assert_eq!(w.says(verb, CODE), 1, "{verb}");
    }
    let refused = w
        .supervisor
        .send_to_tab(Message {
            project: PROJECT,
            session: "tab",
            text: "go on",
            kind: "nudge",
            grounds: json!([]),
            ledger_id: None,
            edited_by_user: false,
            bound: None,
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code, CODE);
    let hands = Hands {
        hand: Hand::User,
        supervisor: w.supervisor.clone(),
        project: PROJECT.into(),
        work_dir: w.repo().display().to_string(),
        token: Some(w.token.clone()),
        under: None,
    };
    let refused = hands
        .perform(Act::ApproveGuard("true".into()))
        .await
        .unwrap_err();
    assert_eq!(refused.code.as_deref(), Some(CODE));

    // A message is kept, and the user is told.
    let said = write_to_it(&w, "How far is the first part?").await;
    assert_eq!(said["held"], true, "{said}");
    assert!(said["notice"].as_str().unwrap().contains("release"));
    act(&w, json!({"action": "wakeNow"})).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(wakes(&w), 0, "{}", w.dump());
    assert!(!marker.exists());
    assert_eq!(w.metas().len(), 1, "only the tab that was there");
    assert_eq!(entry(&w)["status"], "queued");
    assert!(w.supervisor.unanswered_user_messages(PROJECT).len() == 1);
    assert_ne!(status(&w)["health"], "stale");

    release(&w);
    w.until("the kept message is answered", || {
        w.supervisor.unanswered_user_messages(PROJECT).is_empty()
    })
    .await;
    w.until("the queue goes on", || entry(&w)["status"] == "opened")
        .await;
    assert!(marker.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_ends_a_wake_whose_program_ignores_the_polite_end() {
    let w = World::new(scripts(json!([
        {"name": "stuck", "match": "# Wake —", "steps": [
            {"ignore_term": true}, {"say": "Working."}, {"mark": "busy"}, {"hang": true}]},
    ])));
    delegated(&w);
    write_to_it(&w, "Look at everything.").await;
    let busy = w.ground.root.join("marks/busy");
    w.until("the wake runs", || busy.exists()).await;
    let at = Instant::now();
    stop(&w);
    assert_eq!(status(&w)["stop"]["ended"]["running"], json!(["wake"]));
    w.until("the wake is over", || w.runtime.running(PROJECT).is_empty())
        .await;
    assert!(at.elapsed() < OVER, "{:?}", at.elapsed());
    assert!(log(&w).contains("SIGTERM ignored"), "{}", log(&w));
    assert_eq!(status(&w)["lastWake"]["outcome"], "aborted");
    let line = w.ledger().into_iter().find(|l| l["verb"] == "stop-all");
    let line = line.unwrap();
    assert!(line["wakeId"].is_string(), "{line}");
    assert!(
        line["reason"].as_str().unwrap().contains("the wake"),
        "{line}"
    );
    // It was not answered, so the release brings it back.
    release(&w);
    w.until("the next wake", || wakes(&w) == 2).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_ends_the_openers_guard_and_the_entry_stays_queued() {
    let w = World::new(scripts(json!([
        {"name": "brief", "match": "Do ", "steps": [{"say": "Done."}, {"result": {}}]},
    ])));
    w.start_supervisor(json!({}));
    w.supervisor
        .approve_entries(PROJECT, &[brief("A", "Do A")])
        .unwrap();
    let child = w.ground.root.join("child");
    w.guard(&stubborn(&child));
    let (opened, at) = tokio::join!(w.supervisor.open_queued(PROJECT), async {
        w.until("the guard runs", || child.exists()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let at = Instant::now();
        stop(&w);
        at
    });
    assert!(at.elapsed() < OVER, "{:?}", at.elapsed());
    assert!(opened.is_empty());
    gone(&std::fs::read_to_string(&child).unwrap(), at).await;
    let e = entry(&w);
    assert_eq!(e["status"], "queued");
    assert_eq!(e["blocked"]["code"], CODE);
    assert_eq!(w.says("queue.guard", ""), 0, "the guard refused nothing");
    release(&w);
    w.guard("true");
    assert_eq!(w.supervisor.open_queued(PROJECT).await, ["A"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_takes_back_a_tab_that_is_being_opened() {
    let bin = tempfile::tempdir().unwrap();
    let at = bin.path().display().to_string();
    let child = bin.path().join("child");
    let real = std::process::Command::new("/bin/sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap()
        .stdout;
    let shim = format!(
        "#!/bin/sh\nif [ -f '{at}/hang' ]; then case \"$*\" in *'worktree add'*)\nrm '{at}/hang'; {};; esac; fi\nexec '{}' \"$@\"\n",
        stubborn(&child),
        String::from_utf8(real).unwrap().trim()
    );
    std::fs::write(bin.path().join("git"), shim).unwrap();
    std::fs::set_permissions(
        bin.path().join("git"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(bin.path().join("hang"), "").unwrap();
    let path = format!("{at}:{}", std::env::var("PATH").unwrap());
    let brief_script = json!([
        {"name": "brief", "match": "Do ", "steps": [{"say": "Done."}, {"result": {}}]}]);
    let w = World::with_env(scripts(brief_script), &[("PATH", &path)]);
    w.start_supervisor(json!({}));
    w.supervisor
        .approve_entries(PROJECT, &[brief("A", "Do A")])
        .unwrap();
    let (opened, since) = tokio::join!(w.supervisor.open_queued(PROJECT), async {
        w.until("the tree is made", || child.exists()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let since = Instant::now();
        stop(&w);
        since
    });
    assert!(since.elapsed() < OVER, "{:?}", since.elapsed());
    assert!(opened.is_empty());
    gone(&std::fs::read_to_string(&child).unwrap(), since).await;
    assert!(w.metas().is_empty());
    assert_eq!(git(&w.repo(), &["branch", "--list", "marvin/*"]), "");
    let trees = git(&w.repo(), &["worktree", "list"]);
    assert_eq!(trees.lines().count(), 1, "{trees}");
    assert_eq!(entry(&w)["status"], "queued", "{}", entry(&w));
    release(&w);
    assert_eq!(w.supervisor.open_queued(PROJECT).await, ["A"]);
    assert_eq!(w.metas().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_tabs_it_ends_the_work_of_the_supervisors_tabs_and_no_others() {
    let steps = |name: &str| json!([{"ignore_term": true}, {"say": "Working."}, {"mark": name}, {"hang": true}]);
    let w = World::new(scripts(json!([
        {"name": "theirs", "match": "Do A", "steps": steps("theirs")},
        {"name": "mine", "match": "Stay with it", "steps": steps("mine")},
    ])));
    w.start_supervisor(json!({}));
    w.tab("mine", "gated");
    w.turn("mine", "Stay with it");
    w.supervisor
        .set_user_cap(PROJECT, Some(&json!(5)), Hand::User)
        .unwrap();
    w.supervisor
        .approve_entries(PROJECT, &[brief("A", "Do A")])
        .unwrap();
    let opened = w.supervisor.open_queued(PROJECT).await;
    assert_eq!(opened, ["A"], "{}", entry(&w));
    let theirs = entry(&w)["openedSessionId"].as_str().unwrap().to_string();
    let live = |id: &str| w.engine.turns.get(id).is_some_and(|t| !t.ended());
    let tree = w
        .metas()
        .iter()
        .find_map(|m| m["tree"]["path"].as_str().map(PathBuf::from))
        .unwrap();
    let (jobs, wakeups) = (&w.followups.jobs, &w.followups.wakeups);
    let child = |id: &str| w.ground.root.join(format!("child-{id}"));
    for id in ["mine", &theirs] {
        let context = json!({"marvinSessionId": id, "projectId": PROJECT, "cwd": w.repo(),
            "model": "m", "advisorModel": null, "personality": "marvin",
            "permissionStrategy": "auto", "thinkingMode": "high", "depth": 0});
        let context = JobContext(context.as_object().unwrap().clone());
        jobs.start(&stubborn(&child(id)), "watch it", context)
            .unwrap_or_else(|e| panic!("{}", e.error));
        wakeups
            .schedule(
                &json!({"marvinSessionId": id, "projectId": PROJECT, "cwd": w.repo(),
                "model": "m", "advisorModel": null, "personality": "marvin",
                "permissionStrategy": "auto", "thinkingMode": "high", "delaySeconds": 600,
                "reason": "look again", "prompt": "Look again.", "schedulingDepth": 0}),
            )
            .unwrap();
    }
    let marks = w.ground.root.join("marks");
    w.until("both work", || {
        marks.join("mine").exists()
            && marks.join("theirs").exists()
            && child("mine").exists()
            && child(&theirs).exists()
    })
    .await;

    stop(&w);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(live("mine") && live(&theirs), "without the choice, no tab");
    assert_eq!(programs_in(&tree).len(), 1);

    let at = Instant::now();
    act(&w, json!({"action": "stop-all", "tabs": true})).unwrap();
    let job = |id: &str| std::fs::read_to_string(child(id)).unwrap();
    w.until("its programs are gone", || {
        programs_in(&tree).is_empty() && !runs(&job(&theirs))
    })
    .await;
    assert!(!live(&theirs));
    assert!(at.elapsed() < OVER, "{:?}", at.elapsed());
    assert!(live("mine"), "{}", w.dump());
    assert!(runs(&job("mine")));
    let waits = |id: &str| wakeups.list(Some(PROJECT), Some(id)).len();
    assert_eq!((waits("mine"), waits(&theirs)), (1, 0));
    let shown = status(&w)["stop"].clone();
    assert_eq!(shown["tabs"], true);
    assert_eq!(shown["ended"]["tabs"][0]["sessionId"], theirs.as_str());
    assert_eq!(shown["ended"]["tabs"].as_array().unwrap().len(), 1);
    // Nothing is closed and nothing is deleted.
    assert_eq!(w.metas().len(), 2);
    assert!(w.metas().iter().all(|m| m.get("closedAt").is_none()));
    assert!(tree.is_dir());
    let of_tab: Vec<Value> = w
        .ledger()
        .into_iter()
        .filter(|l| l["verb"] == "stop-all" && l["tab"].is_string())
        .collect();
    assert_eq!(of_tab.len(), 1, "{of_tab:?}");
    assert_eq!(of_tab[0]["tab"], theirs.as_str());
    let reason = of_tab[0]["reason"].as_str().unwrap();
    assert!(
        reason.contains("the running turn, 1 background job and 1 scheduled wakeup"),
        "{reason}"
    );
    for left in jobs.list(None) {
        jobs.cancel(&left.id);
    }
    w.until("the user's job ended", || !runs(&job("mine")))
        .await;
}

/// A list that cannot be read is not a licence to guess whose a tab is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_list_of_tabs_that_cannot_be_read_stops_no_tab_and_says_so() {
    let w = World::new(scripts(json!([
        {"name": "mine", "match": "Stay with it", "steps": [{"say": "Working."}, {"hang": true}]},
    ])));
    w.start_supervisor(json!({}));
    w.tab("mine", "gated");
    w.turn("mine", "Stay with it");
    let live = || w.engine.turns.get("mine").is_some_and(|t| !t.ended());
    w.until("it works", live).await;
    let list = w.supervisor.dir(PROJECT).unwrap().join("opened-tabs.json");
    std::fs::write(list, "{").unwrap();
    act(&w, json!({"action": "stop-all", "tabs": true})).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(live());
    assert!(status(&w)["stop"]["ended"]["tabs"].is_null());
    let said = w.ledger().into_iter().find(|l| l["verb"] == "stop-all");
    let said = said.unwrap()["reason"].to_string();
    assert!(said.contains("could not be read"), "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_status_route_shows_it_and_a_kill_or_a_disable_is_no_stop() {
    let w = World::new(scripts(json!([])));
    w.start_supervisor(json!({}));
    let shown = || {
        let reply = w
            .supervisor
            .status_get(Some(&w.token), &Query::of(Some("projectId=proj")));
        serde_json::from_slice::<Value>(&reply.body).unwrap()["status"].clone()
    };
    for action in ["pause", "resume", "kill", "disable"] {
        act(&w, json!({"action": action})).unwrap();
        assert!(shown().get("stop").is_none(), "{action}");
        assert!(!flag(&w).exists(), "{action}");
    }
    let before = w.supervisor.state(PROJECT);
    stop(&w);
    let stop = shown()["stop"].clone();
    assert_eq!(
        (&stop["by"], &stop["tabs"]),
        (&json!("user"), &json!(false))
    );
    assert!(stop["reason"].as_str().unwrap().contains("release"));
    release(&w);
    assert!(shown().get("stop").is_none());
    assert_eq!(w.supervisor.state(PROJECT), before, "no setting changed");
}
