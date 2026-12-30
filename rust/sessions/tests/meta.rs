//! `session-meta`, `session-activity` and `session-attention` `.test.ts`.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_sessions::activity::{Activities, derive_activity};
use marvin_sessions::attention::{ChainCapRefusal, Facts, Raised, decide_attention};
use marvin_sessions::meta::*;
use serde_json::{Value, json};

struct Env {
    dir: tempfile::TempDir,
    work: tempfile::TempDir,
}

fn env() -> Env {
    Env {
        dir: tempfile::tempdir().unwrap(),
        work: tempfile::tempdir().unwrap(),
    }
}

impl Env {
    fn data(&self) -> DataDir {
        DataDir(self.dir.path().to_path_buf())
    }
    fn work(&self) -> String {
        self.work.path().to_string_lossy().into_owned()
    }
    fn meta(&self, project: &str, id: &str, extra: Value) -> Meta {
        let mut meta = json!({
            "version": 1,
            "marvinSessionId": id,
            "projectId": project,
            "workDir": self.work(),
            "createdAt": "2026-09-09T00:00:00.000Z",
            "updatedAt": "2026-09-09T00:00:00.000Z",
            "tree": {"mode": "shared"},
            "posture": posture(),
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            meta[k] = v.clone();
        }
        meta.as_object().unwrap().clone()
    }
    fn seed(&self, work_dir: &str, tree: Value) -> Seed {
        Seed {
            work_dir: work_dir.into(),
            tree,
            posture: posture(),
        }
    }
}

fn posture() -> Value {
    json!({"model": "claude-sonnet-5", "advisorModel": null, "personality": "ultron", "permissionStrategy": "auto", "thinkingMode": "high"})
}

const NOW: i64 = 1_800_000_000_000;

#[test]
fn a_record_round_trips_beside_the_transcript() {
    let env = env();
    let meta = env.meta("proj", "s1", json!({}));
    assert_eq!(write_session_meta(&env.data(), &meta), Ok(()));
    let path = env.data().session_meta_file("proj", "s1").unwrap();
    assert_eq!(path, env.dir.path().join("sessions/proj/s1.meta.json"));
    assert_eq!(
        read_session_meta(&env.data(), "proj", "s1").unwrap(),
        Some(meta)
    );
    assert!(!path.with_extension("json.tmp").exists());
}

#[test]
fn ids_that_could_escape_are_refused() {
    let env = env();
    for id in ["../evil", "a/b"] {
        assert!(write_session_meta(&env.data(), &env.meta("proj", id, json!({}))).is_err());
    }
    assert_eq!(
        read_session_meta(&env.data(), "proj", "../evil").unwrap(),
        None
    );
}

#[test]
fn a_corrupt_file_reads_as_nothing() {
    let env = env();
    fs::create_dir_all(env.data().sessions_dir("proj").unwrap()).unwrap();
    for (id, text) in [
        ("bad", "{not json".to_string()),
        ("old", json!({"version": 0}).to_string()),
    ] {
        fs::write(env.data().session_meta_file("proj", id).unwrap(), text).unwrap();
        assert_eq!(read_session_meta(&env.data(), "proj", id).unwrap(), None);
    }
}

#[test]
fn upsert_creates_then_merges() {
    let env = env();
    let data = env.data();
    let shared = json!({"mode": "shared"});
    let created = upsert_session_meta(
        &data,
        "proj",
        "s2",
        env.seed(&env.work(), shared.clone()),
        &[],
        NOW,
    )
    .unwrap()
    .unwrap();
    assert_eq!(created["tree"], shared);
    assert_eq!(created["createdAt"], created["updatedAt"]);
    let patch = [
        ("title", Some(json!("Renamed"))),
        (
            "lastTurn",
            Some(json!({"turnId": "t1", "startedAt": "2026-09-09T01:00:00.000Z"})),
        ),
    ];
    let seed = env.seed("/elsewhere", json!({"mode": "shared", "lane": ["x"]}));
    let patched = upsert_session_meta(&data, "proj", "s2", seed, &patch, NOW + 1)
        .unwrap()
        .unwrap();
    assert_eq!(patched["workDir"], env.work());
    assert_eq!(patched["tree"], shared);
    assert_eq!(patched["title"], "Renamed");
    assert_eq!(patched["lastTurn"]["turnId"], "t1");
    assert_eq!(patched["createdAt"], created["createdAt"]);
}

#[test]
fn update_patches_and_leaves_a_missing_one_missing() {
    let env = env();
    let data = env.data();
    let title = [("title", Some(json!("x")))];
    assert_eq!(
        update_session_meta(&data, "proj", "nope", &title, NOW).unwrap(),
        None
    );
    write_session_meta(&data, &env.meta("proj", "s2", json!({"title": "Renamed"}))).unwrap();
    let closed = [("closedAt", Some(json!("2026-09-09T02:00:00.000Z")))];
    let meta = update_session_meta(&data, "proj", "s2", &closed, NOW)
        .unwrap()
        .unwrap();
    assert_eq!(meta["closedAt"], "2026-09-09T02:00:00.000Z");
    assert_eq!(meta["title"], "Renamed");
}

fn ids(metas: &[Meta]) -> Vec<&str> {
    let mut ids: Vec<&str> = metas
        .iter()
        .map(|m| m["marvinSessionId"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[test]
fn lists_every_meta_of_a_project() {
    let env = env();
    for id in ["s1", "s2"] {
        write_session_meta(&env.data(), &env.meta("proj", id, json!({}))).unwrap();
    }
    assert_eq!(
        ids(&list_session_metas(&env.data(), "proj").unwrap()),
        ["s1", "s2"]
    );
    assert!(list_session_metas(&env.data(), "other").unwrap().is_empty());
}

#[test]
fn a_shared_session_runs_in_the_project_root() {
    let env = env();
    assert_eq!(
        resolve_session_cwd(&env.meta("p", "a", json!({}))),
        (env.work(), true)
    );
}

#[test]
fn a_worktree_session_runs_in_its_tree() {
    let env = env();
    let tree = env.work.path().join(".marvin/worktrees/tab-x");
    let path = tree.to_string_lossy().into_owned();
    let meta = env.meta(
        "p",
        "b",
        json!({"tree": {"mode": "worktree", "path": path}}),
    );
    assert_eq!(resolve_session_cwd(&meta), (path, false));
    fs::create_dir_all(&tree).unwrap();
    assert!(resolve_session_cwd(&meta).1);
}

#[test]
fn lanes_are_normalised_deduped_and_capped() {
    let lane = json!(["src/api/", "src/api", "./docs", "docs\\guides"]);
    assert_eq!(
        normalise_lane(&lane).unwrap(),
        ["src/api", "docs", "docs/guides"]
    );
    let many: Vec<String> = (0..40).map(|i| format!("p{i}")).collect();
    assert_eq!(normalise_lane(&json!(many)).unwrap().len(), 32);
}

#[test]
fn escaping_lanes_are_refused() {
    for lane in ["/etc", "../x", "a/../../b"] {
        assert_eq!(normalise_lane(&json!([lane])), None);
    }
}

#[test]
fn the_root_lane() {
    assert_eq!(normalise_lane(&json!(["."])).unwrap(), ["."]);
    assert_eq!(normalise_lane(&json!("nope")), None);
    assert!(normalise_lane(&json!([42, "  "])).unwrap().is_empty());
}

/// A fixed mtime, so that "unchanged" is exact.
fn pin(env: &Env, id: &str, seconds: u64) {
    let file = fs::File::options()
        .append(true)
        .open(env.data().session_meta_file("p", id).unwrap())
        .unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

const T: u64 = 1_800_000_000;

fn titled(cache: MetaCache, env: &Env, id: &str) -> Value {
    let all = cache
        .list(&env.data(), "p", &ListOptions::default(), NOW)
        .unwrap();
    all.into_iter()
        .find(|m| m["marvinSessionId"] == id)
        .map(|m| m["title"].clone())
        .unwrap_or_default()
}

fn three(env: &Env) {
    for id in ["s1", "s2", "s3"] {
        write_session_meta(&env.data(), &env.meta("p", id, json!({"title": "aaaa"}))).unwrap();
    }
}

fn same_size_rewrite(env: &Env, id: &str) {
    let path = env.data().session_meta_file("p", id).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let next = text.replace("\"aaaa\"", "\"bbbb\"");
    assert_eq!(next.len(), text.len());
    fs::write(path, next).unwrap();
}

#[test]
fn the_cached_listing_returns_what_the_plain_one_does() {
    let env = env();
    three(&env);
    fs::write(
        env.data().session_meta_file("p", "broken").unwrap(),
        "{ nope",
    )
    .unwrap();
    let plain = list_session_metas(&env.data(), "p").unwrap();
    let cache = MetaCache;
    let list = |p: &str| {
        cache
            .list(&env.data(), p, &ListOptions::default(), NOW)
            .unwrap()
    };
    assert_eq!(list("p"), plain);
    assert_eq!(ids(&plain), ["s1", "s2", "s3"]);
    assert!(list("../etc").is_empty());
    assert!(list("no-such-project").is_empty());
}

#[test]
fn an_unchanged_file_is_not_read_again() {
    let env = env();
    three(&env);
    pin(&env, "s1", T);
    let cache = MetaCache;
    assert_eq!(titled(cache, &env, "s1"), "aaaa");
    same_size_rewrite(&env, "s1");
    pin(&env, "s1", T);
    assert_eq!(titled(cache, &env, "s1"), "aaaa");
}

#[test]
fn a_changed_file_is_read_again() {
    let env = env();
    three(&env);
    let cache = MetaCache;
    titled(cache, &env, "s1");
    same_size_rewrite(&env, "s1");
    pin(&env, "s1", T + 1);
    assert_eq!(titled(cache, &env, "s1"), "bbbb");
    update_session_meta(
        &env.data(),
        "p",
        "s2",
        &[("title", Some(json!("cccc")))],
        NOW,
    )
    .unwrap();
    assert_eq!(titled(cache, &env, "s2"), "cccc");
    fs::remove_file(env.data().session_meta_file("p", "s3").unwrap()).unwrap();
    let left = cache
        .list(&env.data(), "p", &ListOptions::default(), NOW)
        .unwrap();
    assert_eq!(ids(&left), ["s1", "s2"]);
}

#[test]
fn a_long_closed_meta_is_skipped_unless_asked_for() {
    let env = env();
    three(&env);
    let now = js::date_parse("2026-12-03T12:00:00.000Z").unwrap();
    for (id, at) in [
        ("old-closed", now - CLOSED_META_SKIP_MS - 60_000),
        ("new-closed", now - 60_000),
    ] {
        let meta = env.meta("p", id, json!({"closedAt": js::iso(at)}));
        write_session_meta(&env.data(), &meta).unwrap();
    }
    let cache = MetaCache;
    let skip = ListOptions {
        skip_closed_older_than_ms: Some(CLOSED_META_SKIP_MS),
        ..ListOptions::default()
    };
    let mut include = skip.clone();
    include.include.insert("old-closed".into());
    let list = |o: &ListOptions| cache.list(&env.data(), "p", o, now).unwrap();
    assert_eq!(ids(&list(&skip)), ["new-closed", "s1", "s2", "s3"]);
    assert_eq!(list(&include).len(), 5);
    assert_eq!(list(&ListOptions::default()).len(), 5);
    update_session_meta(&env.data(), "p", "old-closed", &[("closedAt", None)], now).unwrap();
    // As the store's write does, so the next listing sees it.
    assert_eq!(cache.list(&env.data(), "p", &skip, now).unwrap().len(), 5);
}

fn assistant(content: Value) -> Value {
    json!({"type": "assistant", "message": {"content": content}})
}

#[test]
fn activity_is_derived_from_stream_events() {
    let bash = json!({"type": "tool_use", "name": "Bash", "input": {}});
    let tool = |name: &str| Some(("tool", Some(name.to_string())));
    assert_eq!(derive_activity(&assistant(json!([bash]))), tool("Bash"));
    assert_eq!(
        derive_activity(&assistant(json!([{"type": "text", "text": "hi"}]))),
        Some(("writing", None))
    );
    let both = json!([{"type": "text", "text": "…"}, {"type": "tool_use", "name": "Read"}]);
    assert_eq!(derive_activity(&assistant(both)), tool("Read"));
    assert_eq!(
        derive_activity(
            &json!({"type": "user", "message": {"content": [{"type": "tool_result"}]}})
        ),
        Some(("thinking", None))
    );
    for none in [
        json!({"type": "system", "subtype": "init"}),
        json!({"type": "result"}),
        Value::Null,
        assistant(json!([{"type": "thinking"}])),
    ] {
        assert_eq!(derive_activity(&none), None);
    }
}

#[test]
fn activity_is_announced_on_change_only() {
    let mut all = Activities::default();
    let bash = assistant(json!([{"type": "tool_use", "name": "Bash"}]));
    let text = assistant(json!([{"type": "text", "text": "x"}]));
    let announced = [
        all.set("a", "t1", "thinking", None, NOW).is_some(),
        all.note_event("a", "t1", &bash, NOW).is_some(),
        all.note_event("a", "t1", &bash, NOW).is_some(),
        all.note_event("b", "t9", &text, NOW).is_some(),
        all.note_event("a", "t1", &json!({"type": "system"}), NOW)
            .is_some(),
    ];
    assert_eq!(announced, [true, true, false, true, false]);
    assert_eq!(all.get("a").unwrap().tool.as_deref(), Some("Bash"));
    assert_eq!(all.get("b").unwrap().state, "writing");
    all.clear("a");
    assert!(all.get("a").is_none() && all.get("b").is_some());
}

#[test]
fn a_new_turn_announces_the_same_state_again() {
    let mut all = Activities::default();
    assert!(all.set("a", "t1", "thinking", None, NOW).is_some());
    assert!(all.set("a", "t2", "thinking", None, NOW).is_some());
    assert_eq!(all.get("a").unwrap().turn_id, "t2");
}

const HUMAN: TurnStart = TurnStart {
    human: true,
    by_supervisor: false,
};

#[test]
fn a_turn_start_clears_attention() {
    let cleared = vec![("attention", None)];
    let machine = TurnStart {
        human: false,
        by_supervisor: false,
    };
    assert_eq!(attention_at_start(machine, NOW), cleared);
    let supervisor = TurnStart {
        human: true,
        by_supervisor: true,
    };
    assert_eq!(attention_at_start(supervisor, NOW), cleared);
    let mut user = cleared;
    user.push(("lastUserTurnAt", Some(json!(js::iso(NOW)))));
    assert_eq!(attention_at_start(HUMAN, NOW), user);
}

#[test]
fn a_turn_end_sets_attention_only_when_raised() {
    assert_eq!(attention_at_end(None, NOW), None);
    let raised = Raised {
        kind: "prose-question",
        excerpt: "q?".into(),
        turn_id: "t1".into(),
    };
    let want =
        json!({"kind": "prose-question", "excerpt": "q?", "turnId": "t1", "since": js::iso(NOW)});
    assert_eq!(
        attention_at_end(Some(&raised), NOW).unwrap(),
        [("attention", Some(want))]
    );
}

const ASK: &str = "I changed the migration.\n\nShall I go ahead with step 1?";

fn facts(final_text: &str) -> Facts<'_> {
    Facts {
        turn_id: "t1",
        final_text,
        asked_user_question: false,
        scope_met: false,
        waiting_on_own: false,
        chain_cap: None,
        prose_question_off: false,
    }
}

#[test]
fn a_closing_question_raises() {
    let got = decide_attention(&facts(ASK)).unwrap();
    assert_eq!(
        (got.kind, got.excerpt.as_str(), got.turn_id.as_str()),
        ("prose-question", "Shall I go ahead with step 1?", "t1")
    );
}

#[test]
fn a_blocked_ending_raises() {
    let text = "Pushed to the branch.\n\nI'll wait for your go-ahead before I touch main.";
    assert_eq!(
        decide_attention(&facts(text)).unwrap().kind,
        "prose-question"
    );
}

#[test]
fn a_long_excerpt_is_capped() {
    let text = format!("Context.\n\nShould I {}proceed?", "really ".repeat(100));
    assert!(js::len(&decide_attention(&facts(&text)).unwrap().excerpt) <= 300);
}

#[test]
fn what_keeps_a_question_from_raising() {
    for change in [
        (|f: &mut Facts| f.scope_met = true) as fn(&mut Facts),
        |f| f.asked_user_question = true,
        |f| f.waiting_on_own = true,
        |f| f.prose_question_off = true,
    ] {
        let mut f = facts(ASK);
        change(&mut f);
        assert_eq!(decide_attention(&f), None);
    }
    let middle = "Shall I go ahead? I decided to, and it is done.\n\nAll tests pass.";
    assert_eq!(decide_attention(&facts(middle)), None);
}

#[test]
fn a_chain_cap_refusal_outranks_a_question() {
    let mut f = facts(ASK);
    f.chain_cap = Some(ChainCapRefusal {
        job: true,
        label: "pnpm test:full".into(),
    });
    let got = decide_attention(&f).unwrap();
    assert_eq!(got.kind, "chain-cap");
    assert!(got.excerpt.contains("pnpm test:full"));
    let mut f = facts("done");
    f.prose_question_off = true;
    f.chain_cap = Some(ChainCapRefusal {
        job: false,
        label: "check gate".into(),
    });
    assert_eq!(decide_attention(&f).unwrap().kind, "chain-cap");
}

/// A deeply nested project's id is longer than a session id may be.
#[test]
fn a_long_project_id_is_stored_and_listed() {
    let e = env();
    let project = "p".repeat(200);
    let meta = e.meta(&project, "s-1", json!({}));
    write_session_meta(&e.data(), &meta).unwrap();
    assert!(
        read_session_meta(&e.data(), &project, "s-1")
            .unwrap()
            .is_some()
    );
    assert_eq!(list_session_metas(&e.data(), &project).unwrap().len(), 1);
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
fn a_record_that_cannot_be_read_is_never_replaced() {
    let env = env();
    let tree = json!({"mode": "worktree", "path": "/w/t"});
    write_session_meta(&env.data(), &env.meta("p", "s1", json!({"tree": tree}))).unwrap();
    let file = env.data().session_meta_file("p", "s1").unwrap();
    let data = env.data();
    unreadable(&file, || {
        let start = session_meta_to_start(&data, "p", "s1").unwrap_err();
        assert!(
            start.to_string().contains("s1.meta.json cannot be read"),
            "{start}"
        );
        let seed = env.seed("/w", json!({"mode": "shared"}));
        assert!(upsert_session_meta(&data, "p", "s1", seed, &[], NOW).is_err());
        assert!(write_session_meta(&data, &env.meta("p", "s1", json!({}))).is_err());
    });
    let held = session_meta_to_start(&data, "p", "s1").unwrap().unwrap();
    assert_eq!(held["tree"], tree);
    assert_eq!(session_meta_to_start(&data, "p", "none").unwrap(), None);
}
