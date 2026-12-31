//! What must hold whatever the transcripts and the clients do.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use common::*;
use marvin_base::paths::DataDir;
use marvin_practice_loop::actions::Approve;
use marvin_practice_loop::model::Host;
use marvin_practice_loop::schedule::local;
use marvin_practice_loop::{Store, commit, routes};
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain, auth::Secret};
use serde_json::{Value, json};

/// Every file under `dir` with its bytes, links not followed.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        for entry in fs::read_dir(d).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                pending.push(path);
            } else if meta.is_file() {
                let name = path
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    out
}

#[test]
fn a_run_and_the_verbs_write_below_practice_alone() {
    let w = World::new();
    fs::write(w.work(P).join("CLAUDE.md"), "x").unwrap();
    for (id, d) in [("a", 1), ("b", 2), ("c", 3)] {
        w.put(id, &bad(&format!("2026-01-0{d}")), w.day(d));
    }
    let outside = |all: BTreeMap<String, Vec<u8>>| -> BTreeMap<String, Vec<u8>> {
        all.into_iter()
            .filter(|(name, _)| !name.starts_with("practice/"))
            .collect()
    };
    let before = outside(snapshot(&w.root()));
    w.run(w.day(3) + 1);
    w.store.view(P).unwrap();
    w.store
        .approve(P, "ship.unreviewed", &Approve::default())
        .unwrap();
    w.store.dismiss(P, "graph.first.skipped", "no").unwrap();
    w.store.apply_fit(&w.store.fit(&[])).unwrap();
    w.store.claim_day(P, "2026-01-01").unwrap();
    w.store.reset_ledger(P).unwrap();
    assert_eq!(outside(snapshot(&w.root())), before);
}

#[test]
fn a_project_id_cannot_choose_a_place_to_write() {
    let w = World::new();
    for id in ["..", "../x", "a/b", "", "/tmp"] {
        assert!(w.store.ledger_path(id).is_none(), "{id}");
        assert!(w.store.reset_ledger(id).is_err(), "{id}");
        assert!(!w.store.claim_day(id, "d").unwrap(), "{id}");
        assert!(
            w.store.run(id, &Default::default()).is_err()
                || !w.root().join("practice/ledger.json").exists()
        );
    }
}

#[test]
fn a_run_accepts_nothing_and_a_deny_without_a_way_out_is_refused() {
    let w = World::new();
    w.three_bad();
    for n in 4..9 {
        w.put(&format!("s{n}"), &bad(&format!("2026-01-0{n}")), w.day(n));
    }
    w.run(w.day(9));
    assert!(w.store.rules().is_empty());
    let ledger = w.store.ledger(P);
    assert!(
        ledger["findings"]
            .as_object()
            .unwrap()
            .values()
            .all(|f| f.get("ruleId").is_none())
    );
    let options = Approve {
        tier: Some("deny"),
        ..Approve::default()
    };
    let refused = w.store.approve(P, "graph.first.skipped", &options);
    assert!(
        format!("{refused:?}").contains("only remind"),
        "{refused:?}"
    );
    assert!(w.store.rules().is_empty());
}

#[test]
fn damaged_huge_and_half_written_transcripts_are_named_and_the_rest_counted() {
    let w = World::new();
    let whole = bad("2026-01-01");
    // A line cut off by a crash, lines that are no record, and one still being written.
    let torn = format!("{{\"type\":\"turn.us\nnull\n7\n{whole}{{\"type\":\"turn.user\",\"at\"");
    w.put("torn", &torn, w.day(1));
    w.put("empty", "", w.day(1));
    w.put("binary", "\u{0}\u{1}not a transcript\n", w.day(1));
    w.put("whole", &whole, w.day(2));
    // Larger than a run reads: a hole, so it takes no disk.
    w.put("huge", "", w.day(2));
    let huge = w.store.data.session_file(P, "huge").unwrap();
    fs::File::options()
        .write(true)
        .open(&huge)
        .unwrap()
        .set_len(marvin_practice_loop::run::MAX_TRANSCRIPT_BYTES + 1)
        .unwrap();
    // One line of 40 MB between two good records.
    let mut long = fs::File::create(w.store.data.session_file(P, "long").unwrap()).unwrap();
    long.write_all(whole.as_bytes()).unwrap();
    long.write_all(&vec![b'x'; 40 << 20]).unwrap();
    long.write_all(b"\n").unwrap();
    long.write_all(whole.as_bytes()).unwrap();
    drop(long);
    w.session(P, "huge-mtime", &whole, w.day(2));
    let report = w.report(P, marvin_base::js::now_ms() + 1000);
    let named: HashMap<&str, &str> = report
        .left_out
        .iter()
        .map(|(s, why)| (s.as_str(), why.as_str()))
        .collect();
    assert!(named["torn"].contains("damaged"), "{named:?}");
    assert!(named["huge"].contains("not read"), "{named:?}");
    assert!(named["long"].contains("lines over"), "{named:?}");
    assert!(!named.contains_key("whole"));
    assert_eq!(w.finding("ship.unreviewed")["distinctSessions"], 4);
}

#[test]
fn a_damaged_store_file_is_kept_aside_before_it_is_replaced() {
    let w = World::new();
    w.put("a", &bad("2026-01-01"), w.day(1));
    let ledger = w.store.ledger_path(P).unwrap();
    fs::create_dir_all(ledger.parent().unwrap()).unwrap();
    fs::write(&ledger, "{half a ledger").unwrap();
    fs::write(w.store.dir().join("rules.json"), "{half").unwrap();
    w.run(w.day(2));
    w.store.view(P).unwrap();
    let held = snapshot(&w.store.dir());
    for half in ["{half a ledger", "{half"] {
        assert!(
            held.iter()
                .any(|(n, b)| n.contains(".damaged-") && b == half.as_bytes()),
            "{half}"
        );
    }
}

#[test]
fn two_engines_and_a_user_at_once_lose_nothing() {
    let w = World::new();
    w.three_bad();
    for n in 0..40 {
        w.put(&format!("m{n}"), &bad("2026-01-05"), w.day(4));
    }
    w.run(w.day(9));
    let data = DataDir(w.root());
    let ids = ["graph.first.skipped", "turn.stalled", "scope.met.missing"];
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let data = data.clone();
            scope.spawn(move || {
                let store = Store::new(data);
                for _ in 0..6 {
                    let options = marvin_practice_loop::run::RunOptions {
                        live_grace_ms: 0.0,
                        force: true,
                        ..Default::default()
                    };
                    store.run(P, &options).unwrap();
                }
            });
        }
        let data = data.clone();
        scope.spawn(move || {
            let store = Store::new(data);
            store
                .approve(P, "ship.unreviewed", &Approve::default())
                .unwrap();
            for id in ids {
                store.dismiss(P, id, "mine").unwrap();
            }
        });
    });
    // What the user did during the runs is still there.
    assert_eq!(w.state("ship.unreviewed"), "active");
    for id in ids {
        assert_eq!(w.finding(id)["dismissReason"], "mine", "{id}");
    }
    assert_eq!(w.store.rules().len(), 1);
    assert!(
        !snapshot(&w.store.dir())
            .keys()
            .any(|n| n.contains(".damaged-") || n.contains(".tmp"))
    );
}

/// Noon of a day, in whatever zone the machine is in.
fn at_hour(day: i64, hour: u32) -> i64 {
    let mut t = 1_790_000_000_000 + day * DAY;
    t -= t % 3_600_000;
    while local(t).1 != hour {
        t += 3_600_000;
    }
    t
}

#[test]
fn the_nightly_run_is_once_a_day_across_restarts_and_never_made_up() {
    let w = World::new();
    let projects = vec![P.to_string(), "p-other".to_string()];
    w.store.write_config(&json!({ "hour": 3 })).unwrap();
    assert!(
        w.store.due(at_hour(1, 3), &projects).is_empty(),
        "off until opted in"
    );
    w.store.write_config(&json!({ "enabled": true })).unwrap();
    assert!(w.store.due(at_hour(1, 4), &projects).is_empty());
    assert_eq!(w.store.due(at_hour(1, 3), &projects), projects);
    assert!(w.store.due(at_hour(1, 3) + 60_000, &projects).is_empty());
    // A second engine, or this one after a restart.
    let again = Store::new(DataDir(w.root()));
    assert!(again.due(at_hour(1, 3) + 120_000, &projects).is_empty());
    // Asleep for several nights: woken outside the hour, nothing; at the hour, one run.
    assert!(again.due(at_hour(6, 9), &projects).is_empty());
    assert_eq!(again.due(at_hour(7, 3), &projects), projects);
    assert!(again.due(at_hour(7, 3) + 1000, &projects).is_empty());
}

#[test]
fn the_timer_runs_off_the_async_thread() {
    let w = World::new();
    w.put("a", &bad("2026-01-01"), w.day(1));
    let hour = local(marvin_base::js::now_ms()).1;
    w.store
        .write_config(&json!({ "enabled": true, "hour": hour }))
        .unwrap();
    let store = Arc::new(Store::new(DataDir(w.root())));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let timer = tokio::spawn(marvin_practice_loop::schedule::nightly(
            Arc::clone(&store),
            || vec![P.to_string()],
            |_| Default::default(),
        ));
        // Another task on the one thread keeps going while the run does its work.
        for _ in 0..200 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            if !store.ledger(P)["runs"].as_array().unwrap().is_empty() {
                break;
            }
        }
        timer.abort();
    });
    assert_eq!(store.ledger(P)["runs"].as_array().unwrap().len(), 1);
}

struct NoKeys;
impl Keychain for NoKeys {
    fn read(&self) -> Option<Secret> {
        None
    }
}
struct Offline;
impl Http for Offline {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        unreachable!("no test reaches the network")
    }
}

/// A repository, a stand-in `claude` that records what it was given, and the
/// commit message route.
struct Commit {
    w: World,
    repo: String,
    script: std::path::PathBuf,
}

impl Commit {
    fn new(body: &str) -> Commit {
        let w = World::new();
        let repo = w.work(P).to_string_lossy().into_owned();
        let script = w.root().join("claude");
        let record = w.root().join("argv");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\000' \"$a\"; done > '{0}'\nprintf '%s' \"$CLAUDE_CODE_DISABLE_FILE_MENTIONS\" > '{0}.env'\n{body}\n",
                record.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let c = Commit { w, repo, script };
        c.git(&["init", "-q"]);
        c.git(&["config", "user.email", "a@example.invalid"]);
        c.git(&["config", "user.name", "A"]);
        c
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.repo)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn argv(&self) -> Vec<String> {
        let raw = fs::read_to_string(self.w.root().join("argv")).unwrap_or_default();
        raw.split_terminator('\0').map(str::to_string).collect()
    }

    fn post(&self, body: Value) -> (u16, Value) {
        let root = self.w.root();
        let env = HashMap::from([(
            "MARVIN_COMMIT_MESSAGE_MODEL".to_string(),
            "m-test".to_string(),
        )]);
        let cache = Cache::default();
        let ctx = Ctx {
            data_dir: &root,
            home: &root,
            cwd: &root,
            env: &env,
            macos: false,
            keychain: &NoKeys,
            http: &Offline,
            cache: &cache,
        };
        let files = marvin_files::ctx::Ctx {
            data_dir: DataDir(root.clone()),
            server_dir: root.to_string_lossy().into_owned(),
            home: root.to_string_lossy().into_owned(),
            env: Vec::new(),
            trash: "/usr/bin/false".into(),
        };
        let fake = Fake::default();
        let host = Host {
            ctx: &ctx,
            executable: self.script.clone(),
            env: BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]),
            model: &fake,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let reply = runtime.block_on(commit::route(&host, &files, body.to_string().as_bytes()));
        let body = String::from_utf8_lossy(&reply.body);
        (
            reply.status,
            serde_json::from_str(&body).unwrap_or_else(|_| panic!("{} {body}", reply.status)),
        )
    }
}

const SAYS: &str = "printf '%s\\n' 'not json' '{\"type\":\"result\",\"result\":\"```\\nfeat: add the kestrel\\n```\",\"total_cost_usd\":0.5}'";

/// ADR-0012: the message is drafted from the change itself.
#[test]
fn the_commit_message_runs_no_program_of_the_repository() {
    let c = Commit::new(SAYS);
    let ran = Path::new(&c.repo).join(".git/ran");
    let program = format!("touch '{}'; echo never-this #", ran.display());
    fs::create_dir_all(Path::new(&c.repo).join(".git/info")).unwrap();
    fs::write(
        Path::new(&c.repo).join(".git/info/attributes"),
        "* diff=d\n",
    )
    .unwrap();
    fs::write(Path::new(&c.repo).join("kestrel.txt"), "kestrel\n").unwrap();
    c.git(&["add", "kestrel.txt"]);
    for name in ["diff.external", "diff.d.textconv"] {
        c.git(&["config", name, &program]);
    }
    let (status, body) = c.post(json!({ "cwd": c.repo }));
    assert_eq!(status, 200, "{body}");
    assert!(c.argv()[1].contains("+kestrel"));
    assert!(!ran.exists());
}

#[test]
fn the_commit_message_is_drafted_with_no_tool_and_nothing_is_committed() {
    let c = Commit::new(SAYS);
    let (status, body) = c.post(json!({ "cwd": c.repo }));
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("nothing-staged"))
    );
    assert!(c.argv().is_empty(), "no model call with nothing staged");

    fs::write(Path::new(&c.repo).join("kestrel.txt"), "kestrel\n").unwrap();
    fs::write(Path::new(&c.repo).join("unstaged.txt"), "marmot-secret\n").unwrap();
    c.git(&["add", "kestrel.txt"]);
    let (status, body) = c.post(json!({ "cwd": c.repo }));
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "ok": true, "message": "feat: add the kestrel", "truncated": false, "model": "m-test", "costUsd": 0.5 })
    );
    let argv = c.argv();
    let prompt = &argv[1];
    assert!(prompt.starts_with("Write a git commit message for the staged diff below.\n"));
    assert!(
        prompt.contains("+kestrel")
            && !prompt.contains("marmot-secret")
            && !prompt.contains("unstaged.txt")
    );
    assert_eq!(
        argv[2..],
        [
            "--output-format",
            "stream-json",
            "--verbose",
            "--model",
            "m-test",
            "--tools",
            "",
            "--strict-mcp-config",
            "--settings",
            "{\"disableAllHooks\":true,\"crossSessionInbound\":\"refuse\",\"syncClaudeAiSkills\":false,\"syncClaudeAiPlugins\":false,\"disableClaudeAiConnectors\":true,\"pluginConfigs\":{\"cc-plugin-agents-md@builtin\":{\"options\":{\"instructionFiles\":\"claude-md\"}}}}",
            "--setting-sources",
            "user"
        ]
    );
    // The prompt quotes the diff: an `@path` in it attaches no file.
    assert_eq!(
        fs::read_to_string(c.w.root().join("argv.env")).unwrap(),
        "1"
    );
    assert!(c.git(&["log", "--oneline"]).is_empty());
    assert_eq!(c.git(&["diff", "--cached", "--name-only"]), "kestrel.txt\n");

    for (body, status, error) in [
        (json!({}), 400, "cwd required"),
        (json!({ "cwd": "relative" }), 400, "cwd-not-absolute"),
        (json!({ "cwd": "/usr" }), 400, "cwd-not-registered"),
    ] {
        let (got, reply) = c.post(body);
        assert_eq!((got, reply["error"].as_str()), (status, Some(error)));
    }
}

#[test]
fn a_failing_program_is_reported() {
    let c = Commit::new("echo 'no credit' >&2; exit 1");
    fs::write(Path::new(&c.repo).join("a"), "a\n").unwrap();
    c.git(&["add", "a"]);
    let (status, body) = c.post(json!({ "cwd": c.repo }));
    assert_eq!(status, 502);
    assert_eq!(
        body,
        json!({ "error": "generate-failed", "detail": "no credit" })
    );
}

#[test]
fn the_practice_routes_ask_for_a_known_project_and_change_nothing_otherwise() {
    let w = World::new();
    w.three_bad();
    let status = |r: marvin_files::reply::Reply| {
        (r.status, serde_json::from_slice::<Value>(&r.body).unwrap())
    };
    let (code, body) = status(routes::get_practice(&w.store, Some("projectId=nope")));
    assert_eq!(
        (code, body["error"].as_str()),
        (400, Some(marvin_base::projects::UNKNOWN_PROJECT))
    );
    let (code, _) = status(routes::post_findings(
        &w.store,
        None,
        br#"{"projectId":"../x","id":"a","action":"approve"}"#,
    ));
    assert_eq!(code, 400);
    let (code, _) = status(routes::post_findings(&w.store, None, b"{"));
    assert_eq!(code, 400);
    assert!(w.store.rules().is_empty());

    let (code, body) = status(routes::get_practice(&w.store, Some("projectId=p-practice")));
    assert_eq!((code, body["projectId"].as_str()), (200, Some(P)));
    let act = |json: &str| {
        status(routes::post_findings(
            &w.store,
            Some("projectId=p-practice"),
            json.as_bytes(),
        ))
    };
    assert_eq!(act(r#"{"id":"cache.recreated","action":"approve"}"#).0, 409);
    assert_eq!(act(r#"{"action":"approve"}"#).1["error"], "id is required");
    assert_eq!(act(r#"{"id":"x","action":"wipe"}"#).0, 400);
    assert_eq!(act(r#"{"id":"x","action":"dismiss"}"#).0, 404);
    let (code, body) = act(r#"{"id":"ship.unreviewed","action":"approve","tier":"everything"}"#);
    assert_eq!((code, body["rule"]["tier"].as_str()), (200, Some("deny")));
    let (code, body) = status(routes::post_rules(
        &w.store,
        None,
        br#"{"projectId":"p-practice","id":"no","status":"retired"}"#,
    ));
    assert_eq!((code, body["error"].as_str()), (404, Some("unknown rule")));
    let (code, body) = status(routes::post_practice(
        &w.store,
        br#"{"config":{"hour":5,"unknown":1}}"#,
    ));
    assert_eq!((code, body["config"]["hour"].as_u64()), (200, Some(5)));
    assert!(body["config"].get("unknown").is_none());
    let (code, body) = status(routes::post_practice(
        &w.store,
        br#"{"config":{"windowDays":90}}"#,
    ));
    let config = &body["config"];
    assert_eq!((code, config["windowDays"].as_u64()), (200, Some(90)));
    assert_eq!(config["hour"].as_u64(), Some(5));
    assert_eq!(w.store.config()["windowDays"], 90);
    let (code, body) = status(routes::post_run(
        &w.store,
        Some("projectId=p-practice"),
        b"",
    ));
    assert_eq!(
        (code, body["run"]["trigger"].as_str()),
        (200, Some("manual"))
    );
    let (code, body) = status(routes::post_fit(
        &w.store,
        br#"{"projectIds":["../../x"],"apply":false}"#,
    ));
    assert_eq!((code, body["fit"]["samples"].as_u64()), (200, Some(0)));
}

/// `practice.test.ts`: the turn endings, by the breakdown script's words.
#[test]
fn turn_endings() {
    use marvin_sessions::ending::classify_turn_ending;
    for (text, ending) in [
        (
            "Once that's pushed, I'll pick up watching.",
            "blocked-on-human",
        ),
        ("Polling the pipeline now.", "background"),
        ("Want me to commit?", "asked"),
        ("Fixed the lint.", "stopped"),
        ("", "empty"),
    ] {
        assert_eq!(classify_turn_ending(text).as_str(), ending, "{text}");
    }
}

/// `practice-v10.test.ts`: a note injected into a running turn does not end
/// it; a turn a restart left open does not swallow the next one.
#[test]
fn injected_messages_and_restarts() {
    use marvin_practice_loop::extract::parse_session;
    let user = |at: &str, message: &str| json!({"type": "turn.user", "at": at, "message": message});
    let started = |at: &str| json!({"type": "turn.started", "at": at, "turnId": at});
    let read = |at: &str, id: &str| {
        json!({"type": "cli.event", "at": at, "event": {"type": "assistant",
        "message": {"content": [{"type": "tool_use", "id": id, "name": "Read", "input": {"file_path": "/p/a.ts"}}]}}})
    };
    let injected = jsonl(&[
        user("2026-12-20T10:00:00Z", "build the thing"),
        started("2026-12-20T10:00:00Z"),
        read("2026-12-20T10:01:00Z", "1"),
        user("2026-12-20T10:20:00Z", "Supervisor: give it a path"),
        read("2026-12-20T10:21:00Z", "2"),
        read("2026-12-20T10:22:00Z", "3"),
        json!({"type": "turn.completed", "at": "2026-12-20T10:31:00Z"}),
    ]);
    let parsed = parse_session("s", &injected);
    assert_eq!(parsed.turns.len(), 1);
    let turn = &parsed.turns[0];
    assert_eq!(turn.injected, ["Supervisor: give it a path"]);
    assert_eq!(
        turn.tools.iter().map(|c| c.seq).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(turn.ended_at.as_deref(), Some("2026-12-20T10:31:00Z"));

    let restarted = jsonl(&[
        user("2026-12-20T10:00:00Z", "first"),
        started("2026-12-20T10:00:00Z"),
        read("2026-12-20T10:01:00Z", "1"),
        user("2026-12-20T10:40:00Z", "second"),
        started("2026-12-20T10:40:00Z"),
        read("2026-12-20T10:41:00Z", "2"),
        json!({"type": "turn.completed", "at": "2026-12-20T10:45:00Z"}),
    ]);
    assert_eq!(parse_session("s", &restarted).turns.len(), 2);
}

/// The app answers these on its worker threads.
#[allow(dead_code)]
fn the_model_routes_can_be_spawned(
    store: &Store,
    host: &Host<'_>,
    files: &marvin_files::ctx::Ctx,
    around: &routes::Surroundings<'_>,
) {
    fn send<T: Send>(_: T) {}
    send(routes::post_draft(store, host, None, b""));
    send(routes::post_discover(host, files, b""));
    send(routes::post_audit(store, host, around, b""));
    send(commit::route(host, files, b""));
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

#[test]
fn practice_files_that_cannot_be_read_are_never_replaced() {
    let w = World::new();
    w.store.write_config(&json!({ "hour": 3 })).unwrap();
    let config = w.store.dir().join("config.json");
    let refused = unreadable(&config, || {
        w.store.write_config(&json!({ "enabled": true }))
    });
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("config.json cannot be read")
    );
    let note = |l: &mut serde_json::Value| ((), std::mem::replace(&mut l["x"], json!(1)) != 1);
    // The first ledger is written beside the choice, and not without it.
    assert!(unreadable(&config, || w.store.update_ledger(P, note)).is_err());
    assert!(w.store.ledger_projects().is_empty());
    w.store.update_ledger(P, note).unwrap();
    let ledger = w.store.ledger_path(P).unwrap();
    assert!(unreadable(&ledger, || w.store.update_ledger(P, note)).is_err());
}

#[test]
fn a_damaged_setting_costs_only_itself() {
    let w = World::new();
    w.store.write_config(&json!({ "windowDays": 90 })).unwrap();
    let config = w.store.dir().join("config.json");
    let fine = w.store.config();
    let fit = json!({"at": "2026-01-01T00:00:00Z", "samples": 4, "labelled": 2, "method": "m", "rho": 0.5});
    for key in fine.as_object().unwrap().keys() {
        for damaged in [
            json!(null),
            json!("x"),
            json!([1]),
            json!(2.5),
            json!(1e300),
        ] {
            let mut held = fine.clone();
            held["fit"] = fit.clone();
            held[key] = damaged.clone();
            fs::write(&config, held.to_string()).unwrap();
            let read = w.store.config();
            let said = format!("{key} as {damaged}: {read}");
            assert!(read["enabled"].is_boolean(), "{said}");
            for whole in ["hour", "verifyWindow", "windowDays"] {
                assert!(read[whole].is_i64(), "{said}");
            }
            assert!(read["thresholds"]["minSessions"].is_i64(), "{said}");
            assert_eq!(read["weights"], fine["weights"], "{said}");
            // The others are as they were.
            if key != "windowDays" {
                assert_eq!(read["windowDays"], 90, "{said}");
            }
            assert_eq!(read["fit"], fit, "{said}");
        }
    }
    let mut held = fine.clone();
    held["weights"]["cost"] = json!("much");
    held["thresholds"]["minSessions"] = json!({});
    held["fit"] = json!({"at": 4});
    fs::write(&config, held.to_string()).unwrap();
    assert_eq!(w.store.config(), fine);
}
