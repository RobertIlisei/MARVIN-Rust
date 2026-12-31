//! `supervisor-acts.test.ts`, and what of `supervisor-state.test.ts` this
//! package holds: the token, the stored state and the ledger.

#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use common::{EPOCH, PROJECT};
use marvin_base::paths::DataDir;
use marvin_followups::clock::{Clock, TokioClock};
use marvin_followups::supervisor::acts::classify_human_only_act;
use marvin_followups::supervisor::ledger::{Ledger, digest_args};
use marvin_followups::supervisor::state::SupervisorState;
use serde_json::{Value, json};

const SHARED: (&str, &str) = ("/repo", "shared");
const TREE: (&str, &str) = ("/repo/.marvin/worktrees/tab-x", "worktree");

fn item(tool: &str, input: Value, place: (&str, &str)) -> Option<&'static str> {
    classify_human_only_act(tool, &input, place.0, Some(place.1), false).map(|a| a.item)
}

fn bash(command: &str, place: (&str, &str)) -> Option<&'static str> {
    item("Bash", json!({"command": command}), place)
}

#[tokio::test]
async fn integration_is_the_users() {
    for command in [
        "git push",
        "git push origin marvin/tab/fix-flags",
        "cd sub && git push --force-with-lease",
        "git merge marvin/tab/other",
        "gh pr create --fill",
        "glab mr create -t x",
        "glab mr merge 12",
        "gh pr merge 4 --squash",
    ] {
        assert_eq!(bash(command, SHARED), Some("integration"), "{command}");
        assert_eq!(bash(command, TREE), Some("integration"), "{command}");
    }
    let merge = item(
        "mcp__marvin-control__worktree_merge",
        json!({"slug": "x"}),
        SHARED,
    );
    assert_eq!(merge, Some("integration"));
}

#[tokio::test]
async fn gits_global_options_hide_no_subcommand() {
    for (command, want) in [
        ("git -C /repo push origin x", "integration"),
        ("git -c user.name=x push", "integration"),
        (
            "git --git-dir=/repo/.git --work-tree /repo push",
            "integration",
        ),
        ("git --no-pager merge main", "integration"),
        ("git -C /repo reset --hard", "discard"),
        ("git -C ../other branch -D old", "discard"),
        ("git -C \"dir with space\" push", "integration"),
        ("/usr/bin/git push origin x", "integration"),
        ("bash -c 'git -C /repo push'", "integration"),
        ("gh -R o/r pr create --fill", "integration"),
        ("glab --repo o/r mr merge 3", "integration"),
        ("git -C \"dir with space\" reset --hard", "discard"),
    ] {
        assert_eq!(bash(command, TREE), Some(want), "{command}");
    }
    let alias = classify_human_only_act(
        "Bash",
        &json!({"command": "git -c alias.p=push p"}),
        TREE.0,
        Some(TREE.1),
        false,
    )
    .unwrap();
    assert_eq!(alias.item, "integration");
    assert!(alias.label.contains("inline alias"));
    assert_eq!(
        bash("git -C /repo checkout main", SHARED),
        Some("containment")
    );
}

#[tokio::test]
async fn moving_head_is_contained_in_the_shared_checkout_only() {
    for command in [
        "git checkout main",
        "git rebase main",
        "git switch -c x",
        "git stash",
        "git pull",
    ] {
        assert_eq!(bash(command, SHARED), Some("containment"), "{command}");
    }
    for command in [
        "git checkout -b feature",
        "git stash",
        "git pull",
        "git rebase main",
    ] {
        assert_eq!(bash(command, TREE), None, "{command}");
    }
}

#[tokio::test]
async fn discarding_work_is_the_users() {
    for command in [
        "git reset --hard HEAD~1",
        "git checkout -- src/a.ts",
        "git checkout .",
        "git restore src/a.ts",
        "git clean -fd",
        "git worktree remove ../x",
        "git branch -D old",
        "git stash drop",
    ] {
        assert_eq!(bash(command, SHARED), Some("discard"), "{command}");
        assert_eq!(bash(command, TREE), Some("discard"), "{command}");
    }
    assert_eq!(bash("git restore --staged a.ts", TREE), None);
    let remove = item(
        "mcp__marvin-control__worktree_remove",
        json!({"slug": "x"}),
        SHARED,
    );
    assert_eq!(remove, Some("discard"));
}

#[tokio::test]
async fn boundary_paths_are_the_users() {
    for (tool, path) in [
        ("Edit", "/repo/.env"),
        ("Write", "/repo/.env.production"),
        ("Write", "/repo/db/migrations/0002_add.sql"),
        ("Edit", "/repo/.github/workflows/ci.yml"),
        ("Write", "/repo/.gitlab-ci.yml"),
        ("Write", "/repo/src/auth/login.ts"),
    ] {
        assert_eq!(
            item(tool, json!({"file_path": path}), SHARED),
            Some("boundary-path"),
            "{path}"
        );
    }
    assert_eq!(
        item("Write", json!({"file_path": ".env"}), TREE),
        Some("boundary-path")
    );
    assert_eq!(
        item("Edit", json!({"file_path": "/repo/src/flags.ts"}), SHARED),
        None
    );
    for command in [
        "echo KEY=1 > .env",
        "printf x >> .env.local",
        "cat a | tee .gitlab-ci.yml",
        "tee -a db/migrations/1.sql < x",
        "cp tmp.yml .github/workflows/ci.yml",
        "mv new .env",
        "sed -i '' s/a/b/ .env",
    ] {
        assert_eq!(bash(command, TREE), Some("boundary-path"), "{command}");
    }
    assert_eq!(bash("cat .env.example | grep KEY", TREE), None);
    assert_eq!(bash("echo hi > notes.txt", TREE), None);
}

#[tokio::test]
async fn external_tools_are_the_users_and_own_servers_are_not() {
    let plugin = item(
        "mcp__plugin_gitlab_gitlab__merge_merge_request",
        json!({}),
        SHARED,
    );
    assert_eq!(plugin, Some("external-mcp"));
    for tool in [
        "mcp__marvin-graph__graph_query",
        "mcp__marvin-backlog__backlog_add",
        "mcp__playwright__browser_click",
    ] {
        assert_eq!(item(tool, json!({}), SHARED), None, "{tool}");
        // The same name on a server that is not MARVIN's.
        let borrowed = classify_human_only_act(tool, &json!({}), SHARED.0, Some(SHARED.1), true);
        assert_eq!(borrowed.unwrap().item, "external-mcp", "{tool}");
    }
}

#[tokio::test]
async fn ordinary_work_is_not_escalated() {
    for command in [
        "ls -la",
        "pnpm test",
        "git status",
        "git diff",
        "git log --oneline",
        "git add -A",
        "git commit -m x",
        "npx vitest run",
    ] {
        assert_eq!(bash(command, SHARED), None, "{command}");
    }
    assert_eq!(
        item("Read", json!({"file_path": "/repo/.env"}), SHARED),
        None
    );
}

fn stored(dir: &std::path::Path) -> (DataDir, Arc<dyn Clock>) {
    let data = DataDir(dir.to_path_buf());
    (data, Arc::new(TokioClock::from(EPOCH)))
}

fn mode(path: std::path::PathBuf) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test(start_paused = true)]
async fn ships_off_and_has_no_token_before_boot() {
    let dir = tempfile::tempdir().unwrap();
    let (data, clock) = stored(dir.path());
    let state = SupervisorState::new(data, clock);
    assert_eq!(state.get(PROJECT)["mode"], "off");
    assert_eq!(state.delegation(PROJECT, "s"), "off");
    assert!(!state.verify_token(Some("")));
    assert!(!state.verify_token(Some("guess")));
    assert!(!state.verify_token(None));
    assert!(!dir.path().join("supervisor").exists());
}

#[tokio::test(start_paused = true)]
async fn the_token_is_private_exact_and_new_each_start() {
    let dir = tempfile::tempdir().unwrap();
    let (data, clock) = stored(dir.path());
    let ledger = Ledger::new(data.clone(), clock.clone());
    let state = SupervisorState::new(data, clock);
    state.boot(&ledger).unwrap();
    let file = dir.path().join("supervisor/token");
    let token = std::fs::read_to_string(&file).unwrap().trim().to_string();
    assert_eq!(token.len(), 64);
    assert_eq!(mode(file.clone()), 0o600);
    assert!(state.verify_token(Some(&token)));
    assert!(!state.verify_token(Some(&token[1..])));
    assert!(!state.verify_token(Some(&format!("{token}0"))));
    state.boot(&ledger).unwrap();
    assert!(!state.verify_token(Some(&token)));
}

#[tokio::test(start_paused = true)]
async fn boot_takes_nothing_wider_from_a_hand_edited_file() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("supervisor").join(PROJECT);
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("state.json"),
        json!({"mode": "root", "autonomy": {"confirms": "yes"},
               "delegation": {"s1": "everything", "s2": "observe"},
               "caps": {"dailyBudgetUsd": 1e9}, "supervisorSessionId": "00000000-0000-4000-8000-000000000009"})
        .to_string(),
    )
    .unwrap();
    let (data, clock) = stored(dir.path());
    let ledger = Ledger::new(data.clone(), clock.clone());
    let state = SupervisorState::new(data, clock);
    assert!(state.boot(&ledger).unwrap().is_empty());
    let read = state.get(PROJECT);
    assert_eq!(read["mode"], "off");
    assert_eq!(state.delegation(PROJECT, "s1"), "off");
    assert_eq!(state.delegation(PROJECT, "s2"), "observe");
    assert!(read["caps"]["dailyBudgetUsd"].as_f64().unwrap() <= 1_000.0);
    assert!(state.is_supervisor_session("00000000-0000-4000-8000-000000000009"));
    assert!(!state.is_supervisor_session("s2"));
}

#[tokio::test(start_paused = true)]
async fn the_ledger_appends_reads_back_and_skips_a_torn_line() {
    let dir = tempfile::tempdir().unwrap();
    let (data, clock) = stored(dir.path());
    let ledger = Ledger::new(data, clock);
    ledger.append(
        PROJECT,
        &json!({"kind": "control", "verb": "a", "tab": "t1"}),
    );
    ledger.append(
        PROJECT,
        &json!({"kind": "control", "verb": "b", "tab": "t2"}),
    );
    let path = ledger.path(PROJECT).unwrap();
    assert_eq!(mode(path.clone()), 0o600);
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("{\"kind\":\"contr");
    std::fs::write(&path, text).unwrap();
    let all = ledger.read(PROJECT, None, None);
    assert_eq!(all.len(), 2);
    assert_eq!(all[1]["verb"], "b");
    assert_eq!(ledger.read(PROJECT, None, Some("t1")).len(), 1);
    assert_eq!(ledger.read(PROJECT, Some(1), None)[0]["verb"], "b");
    assert!(ledger.path("../x").is_none());

    let one = digest_args(&json!({"a": 1, "b": "secret text"}));
    assert_eq!(one, digest_args(&json!({"b": "secret text", "a": 1})));
    assert!(!one.contains("secret"));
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
async fn a_state_that_could_not_be_read_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("supervisor").join(PROJECT);
    std::fs::create_dir_all(&project).unwrap();
    let file = project.join("state.json");
    std::fs::write(&file, json!({"delegation": {"s2": "observe"}}).to_string()).unwrap();
    let (data, clock) = stored(dir.path());
    let ledger = Ledger::new(data.clone(), clock.clone());
    let state = SupervisorState::new(data, clock);
    let commit = || state.commit(PROJECT, state.get(PROJECT)).unwrap_err();
    let refused = unreadable(&file, || {
        state.boot(&ledger).unwrap();
        commit()
    });
    assert!(refused.contains("cannot be read"), "{refused}");
    // Readable again, but what is held here was not made from it.
    assert!(commit().contains("Restart MARVIN"));
    state.boot(&ledger).unwrap();
    let kept = state.commit(PROJECT, state.get(PROJECT)).unwrap();
    assert_eq!(kept["delegation"]["s2"], "observe");
}

/// A day whose wakes each added all that their session had cost so far.
fn a_day_counted_wrongly(dir: &std::path::Path, clock: &Arc<dyn Clock>, cap: f64) {
    let project = dir.join("supervisor").join(PROJECT);
    std::fs::create_dir_all(&project).unwrap();
    let now = marvin_base::js::iso(clock.now_ms());
    let day = &now[..10];
    std::fs::write(
        project.join("state.json"),
        json!({"mode": "shadow", "paused": true, "pause": {"reason": "budget", "at": now},
            "caps": {"dailyBudgetUsd": cap}, "sdkSessionId": "one",
            "spend": {"day": day, "usd": 5.5, "tabsUsd": 0.5, "ownUsd": 5, "conversationUsd": 4}})
        .to_string(),
    )
    .unwrap();
    let wake = |id: &str, trigger: &str, cost: f64| {
        [
            json!({"at": now, "kind": "wake", "verb": "start", "wakeId": id, "triggers": [trigger]}),
            json!({"at": now, "kind": "wake", "verb": "end", "wakeId": id, "costUsd": cost}),
        ]
    };
    let mut lines = vec![
        json!({"at": "2020-01-01T10:00:00.000Z", "kind": "wake", "verb": "end",
        "wakeId": "old", "costUsd": 9}),
    ];
    lines.extend(wake("a", "question", 0.5));
    lines.extend(wake("b", "message", 1.25));
    lines.push(json!({"at": now, "kind": "verb", "verb": "look_up", "costUsd": 0.25}));
    // One the user stopped.
    lines.extend(wake("c", "message", 0.0));
    lines.extend(wake("d", "question", 1.5));
    lines.push(json!({"at": now, "kind": "rotation", "verb": "rotate"}));
    lines.extend(wake("e", "question", 2.0));
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(project.join("ledger.jsonl"), text).unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_sum_of_running_totals_is_counted_anew_once() {
    let dir = tempfile::tempdir().unwrap();
    let (data, clock) = stored(dir.path());
    a_day_counted_wrongly(dir.path(), &clock, 5.0);
    let ledger = Ledger::new(data.clone(), clock.clone());
    let state = SupervisorState::new(data.clone(), clock.clone());
    state.boot(&ledger).unwrap();
    let held = state.get(PROJECT);
    // 0.5, 0.75, nothing, 0.25, then a new session with 2, and the helper.
    assert_eq!(held["spend"]["ownUsd"], json!(3.75));
    assert_eq!(held["spend"]["usd"], json!(4.25));
    assert_eq!(held["spend"]["conversationUsd"], json!(0.75));
    assert_eq!(held["sdkSessionCostUsd"], json!(2));
    assert_eq!(held["paused"], false, "a false cap does not hold it");
    let said = || {
        let all = ledger.read(PROJECT, None, None);
        all.iter()
            .filter(|l| l["verb"] == "spend.corrected")
            .count()
    };
    assert_eq!(said(), 1);
    let again = SupervisorState::new(data, clock);
    again.boot(&ledger).unwrap();
    assert_eq!(again.get(PROJECT)["spend"], held["spend"]);
    assert_eq!(said(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_cap_that_is_reached_still_holds_after_the_correction() {
    let dir = tempfile::tempdir().unwrap();
    let (data, clock) = stored(dir.path());
    a_day_counted_wrongly(dir.path(), &clock, 4.0);
    let ledger = Ledger::new(data.clone(), clock.clone());
    let state = SupervisorState::new(data, clock);
    state.boot(&ledger).unwrap();
    let held = state.get(PROJECT);
    assert_eq!(held["spend"]["usd"], json!(4.25));
    assert_eq!(held["pause"]["reason"], "budget");
}
