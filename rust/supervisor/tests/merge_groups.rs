//! The standing merge of a busy project (ADR-0153): a red target, groups
//! behind one test, several targets, conflict scripts and a priority branch.
//! Every repository is generated and thrown away.

#![allow(clippy::unwrap_used)]

mod engine_world;
mod merge_lab;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use engine_world::*;
use marvin_files::routes::Query;
use marvin_supervisor::Loop;
use marvin_supervisor::merge::text_digest;
use marvin_turns::answer::Hand;
use merge_lab::git;
use merge_lab::*;
use serde_json::{Value, json};

/// A test that writes a line for each run, and for each commit that passed.
fn counted(lab: &Lab, test: &str) -> String {
    format!(
        "echo run >> '{}'\n{{ {test}\n}} || exit 1\ngit rev-parse HEAD >> '{}'",
        lab.mark("runs"),
        lab.mark("passed")
    )
}

fn runs(lab: &Lab) -> usize {
    let text = std::fs::read_to_string(lab.mark("runs")).unwrap_or_default();
    text.lines().count()
}

/// The tabs in the order they are made. Those that will be told something are
/// closed: a message would start a turn in an open one.
async fn tabs(lab: &Lab, files: &[(&str, &str)]) -> Vec<Tab> {
    let mut out = Vec::new();
    for (name, text) in files {
        let file = format!("{name}.txt");
        let told = ["bad", "other"].contains(name);
        let how = if told { WIDE } else { UNCLOSED };
        out.push(lab.tab(name, &[(&file, text)], how).await);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    out
}

/// Passes until one changes nothing. A pass stops at each new conflict.
async fn settled(lab: &Lab) -> Vec<String> {
    let mut merged = Vec::new();
    for _ in 0..12 {
        let r = lab.run().await;
        let quiet = r.merged.is_empty() && r.stopped.is_none();
        merged.extend(r.merged);
        if quiet {
            return merged;
        }
    }
    panic!("it does not settle: {}", lab.w.dump());
}

fn said(record: &Value) -> (&str, &str) {
    (
        record["status"].as_str().unwrap_or("-"),
        record["code"].as_str().unwrap_or("-"),
    )
}

fn files_of(lab: &Lab, branch: &str) -> Vec<String> {
    git(&lab.repo(), &["ls-tree", "-r", "--name-only", branch])
        .lines()
        .filter(|f| *f != ".gitignore")
        .map(str::to_string)
        .collect()
}

/// A commit of `text` to `file` on `branch`, by the user.
fn commit_to(lab: &Lab, branch: &str, file: &str, text: &str) {
    let on = git(&lab.repo(), &["symbolic-ref", "--short", "HEAD"]);
    git(&lab.repo(), &["checkout", "-q", branch]);
    let at = lab.repo().join(file);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
    git(&lab.repo(), &["add", "-A"]);
    git(
        &lab.repo(),
        &["commit", "-qm", &format!("{file} on {branch}")],
    );
    git(&lab.repo(), &["checkout", "-q", &on]);
}

// ── good, bad, unsteady and conflicting branches ────────────────────────────

/// Red for `bad`, and for every other run that sees `unsteady`.
fn mixed_test(lab: &Lab) -> String {
    let seen = lab.mark("unsteady-seen");
    let step = lab.mark("count");
    let kill = lab.mark("kill");
    counted(
        lab,
        &format!(
            "if [ -f '{kill}' ]; then set --; . '{step}'; fi\n\
             test ! -f bad.txt && {{ test ! -f unsteady.txt || {{ \
             if [ -f '{seen}' ]; then rm '{seen}'; true; else touch '{seen}'; false; fi; }}; }}"
        ),
    )
}

async fn mixed(lab: &Lab) -> Vec<Tab> {
    let mut all = tabs(lab, &[("one", "1\n"), ("bad", "b\n"), ("two", "2\n")]).await;
    let readme = [("readme.txt", "from the tab\n")];
    all.push(lab.tab("conflicting", &readme, WIDE).await);
    tokio::time::sleep(Duration::from_millis(5)).await;
    all.extend(tabs(lab, &[("unsteady", "u\n"), ("three", "3\n")]).await);
    commit_to(lab, "integration", "readme.txt", "from the target\n");
    all
}

/// Exactly the good ones are in, each as a merge commit of its own, their tabs
/// are closed, and the two others say why not.
fn exactly_the_good_ones(lab: &Lab, all: &[Tab]) {
    assert_eq!(
        files_of(lab, "integration"),
        [
            "one.txt",
            "readme.txt",
            "three.txt",
            "two.txt",
            "unsteady.txt"
        ],
        "{}",
        lab.w.dump()
    );
    let readme = git(&lab.repo(), &["show", "integration:readme.txt"]);
    assert_eq!(readme, "from the target");
    let merges = git(
        &lab.repo(),
        &["rev-list", "--merges", "--count", "integration"],
    );
    assert_eq!(merges, "4");
    for tab in all {
        let record = lab.record(&tab.branch);
        let wanted = match tab.session.as_str() {
            "sess-bad" => ("failed", "gate-failed"),
            "sess-conflicting" => ("skipped", "conflict"),
            _ => ("merged", "merged"),
        };
        assert_eq!(
            said(&record),
            wanted,
            "{}: {record}\nits tree: {:?}",
            tab.branch,
            Command::new("git")
                .args(["status", "--porcelain"])
                .current_dir(&tab.dir)
                .output()
        );
        let closed = lab
            .w
            .metas()
            .iter()
            .find(|m| m["marvinSessionId"] == tab.session.as_str())
            .is_some_and(|m| m.get("closedAt").is_some());
        assert!(closed, "{}", tab.branch);
    }
    assert!(lab.scratch().is_empty(), "{:?}", lab.scratch());
    assert!(!lab.worktrees().contains("merge-scratch"));
    lab.argv_is_safe();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exactly_the_good_branches_are_merged() {
    for group in [1, 6] {
        let lab = Lab::new();
        let all = mixed(&lab).await;
        lab.authorise(json!({"gate": mixed_test(&lab), "group": group}));
        settled(&lab).await;
        exactly_the_good_ones(&lab, &all);
        // The target moved several times after the verdict on `bad`.
        let lines = lab.lines("merge.gate");
        let alone = |who: &str| {
            let who = format!("{who}: ");
            let all = lines.iter().filter_map(|l| l["reason"].as_str());
            all.filter(|r| r.starts_with(&who)).count()
        };
        assert_eq!(alone("marvin/tab/bad"), 2, "group {group}: {lines:#?}");
        // In groups of one the first branch is in before the first failure, so
        // the target's state is known to pass.
        let asked = usize::from(group == 6);
        assert_eq!(alone("integration alone"), asked, "group {group}");
    }
}

/// The pass is killed at its first step, the next one at its second, and so on.
/// A step is what changes something, a prediction, or a test. Between the steps
/// it only reads, so a kill there is the same as one at the next step. Every
/// second time the step is done and only its answer is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pass_killed_at_every_step_ends_with_exactly_the_good_ones() {
    let mut lab = Lab::new();
    let all = mixed(&lab).await;
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    let first = lab.tip("integration");
    lab.authorise(json!({"gate": mixed_test(&lab), "group": 6}));
    let child = lab.mark("child");
    let mut kills = 0;
    for step in 1..200 {
        lab.put("kill", &step.to_string());
        if step % 2 == 0 {
            lab.put("kill-after", "");
        } else {
            let _ = std::fs::remove_file(lab.mark("kill-after"));
        }
        let _ = std::fs::remove_file(&child);
        let killed = tokio::select! {
            r = lab.run() => {
                if r.merged.is_empty() && r.stopped.is_none() {
                    break;
                }
                false
            }
            () = lab.w.until("the step", || Path::new(&child).exists()) => true,
        };
        kills += usize::from(killed);
        // Whatever moved, moved to a commit whose test passed, and whole.
        let tip = lab.tip("integration");
        let passed = std::fs::read_to_string(lab.mark("passed")).unwrap_or_default();
        assert!(
            tip == first || passed.lines().any(|p| p == tip),
            "step {step}"
        );
        assert_eq!(git(&lab.repo(), &["rev-parse", "HEAD"]), tip);
        assert_eq!(git(&lab.repo(), &["status", "--porcelain"]), "", "{step}");
        assert!(!lab.repo().join(".git/MERGE_HEAD").exists(), "{step}");
        for tab in &all {
            if lab.record(&tab.branch)["status"] == "failed" {
                assert_eq!(tab.session, "sess-bad", "step {step}: {}", lab.w.dump());
            }
        }
        if killed {
            // The next engine knows only what is on disk.
            lab.state = Arc::default();
        }
    }
    let _ = std::fs::remove_file(lab.mark("kill"));
    println!("{kills} passes were killed");
    assert!(kills > 10, "{kills}");
    settled(&lab).await;
    exactly_the_good_ones(&lab, &all);
}

// ── a red target (6.1) ──────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_red_target_blames_no_branch_and_takes_the_repair() {
    let lab = Lab::new();
    let work = tabs(&lab, &[("a", "a\n"), ("b", "b\n")]).await;
    lab.authorise(json!({"gate": counted(&lab, "test -f repair.txt")}));
    let r = lab.run().await;
    assert!(r.merged.is_empty(), "{r:?}");
    for tab in &work {
        let record = lab.record(&tab.branch);
        assert_eq!(said(&record), ("waiting", "target-red"), "{record}");
        let reason = record["reason"].as_str().unwrap();
        assert!(
            reason.contains("integration fails its own test"),
            "{reason}"
        );
        assert!(record["report"].is_null() && record["reported"].is_null());
    }
    assert_eq!(runs(&lab), 3, "each branch once, the target once");
    let red = lab.w.supervisor.merge_view(PROJECT)["authorisations"][0]["red"].clone();
    assert_eq!(red["commit"], lab.tip("integration"), "{red}");
    // The same branches on the same target are not tested once more.
    lab.run().await;
    assert_eq!(runs(&lab), 3);

    let repair = tabs(&lab, &[("repair", "r\n")]).await;
    let r = lab.run().await;
    assert_eq!(
        r.merged,
        [&repair[0], &work[0], &work[1]].map(|t| t.branch.clone()),
        "{}",
        lab.w.dump()
    );
    assert!(lab.w.supervisor.merge_view(PROJECT)["authorisations"][0]["red"].is_null());
}

/// The user may ask for a second look, which forgets what was tested.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retry_by_the_user_tests_again() {
    let lab = Lab::new();
    let tab = &tabs(&lab, &[("a", "a\n")]).await[0];
    let fixed = lab.mark("fixed");
    lab.authorise(json!({"gate": counted(&lab, &format!("test -f '{fixed}'"))}));
    lab.run().await;
    lab.put("fixed", "");
    lab.run().await;
    assert_eq!(said(&lab.record(&tab.branch)), ("waiting", "target-red"));
    let body = json!({"projectId": PROJECT, "action": "retry"}).to_string();
    let s = &lab.w.supervisor;
    let reply = s
        .merge_post(Some(&lab.w.token), Hand::User, body.as_bytes())
        .await;
    assert_eq!(reply.status, 200);
    // The route starts a pass of its own.
    lab.w
        .until("merged", || lab.record(&tab.branch)["status"] == "merged")
        .await;
}

/// A red target wakes the supervisor as the target's, not as a branch's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_red_target_is_said_once_in_the_ledger() {
    let lab = Lab::new();
    tabs(&lab, &[("a", "a\n"), ("b", "b\n")]).await;
    lab.authorise(json!({"gate": "exit 4"}));
    lab.run().await;
    lab.run().await;
    let lines = lab.lines("merge.target-red");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let reason = lines[0]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("integration fails its own test"),
        "{reason}"
    );
    assert!(lines[0]["tab"].is_null());
}

// ── one failure is no verdict (6.3) ─────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failure_that_also_passes_merges_and_is_named_unsteady() {
    let lab = Lab::new();
    let tab = &tabs(&lab, &[("unsteady", "u\n")]).await[0];
    lab.authorise(json!({"gate": mixed_test(&lab)}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    assert_eq!(runs(&lab), 3, "it, the target, it once more");
    let lines = lab.lines("merge.unsteady");
    assert_eq!(lines.len(), 1);
    assert!(lines[0]["reason"].as_str().unwrap().contains(&tab.branch));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_branch_is_blamed_after_two_failures_and_a_green_target() {
    let lab = Lab::new();
    let all = tabs(&lab, &[("bad", "1\n"), ("other", "2\n")]).await;
    lab.authorise(json!({"gate": counted(&lab, "echo why it fails; test ! -f bad.txt && test ! -f other.txt")}));
    lab.run().await;
    for tab in &all {
        let record = lab.record(&tab.branch);
        assert_eq!(said(&record), ("failed", "gate-failed"));
        assert!(record["report"].as_str().unwrap().contains("why it fails"));
    }
    assert_eq!(runs(&lab), 5, "two each, and the target once");
    // Nothing changed: no test is spent on them again.
    lab.run().await;
    assert_eq!(runs(&lab), 5);
    // Nor when only the target moved.
    commit_to(&lab, "integration", "later.txt", "later\n");
    lab.run().await;
    assert_eq!(runs(&lab), 5);
    // A new commit on the branch is judged anew, and the target with it.
    git(&all[0].dir, &["rm", "-q", "bad.txt"]);
    std::fs::write(all[0].dir.join("good.txt"), "good\n").unwrap();
    git(&all[0].dir, &["add", "-A"]);
    git(&all[0].dir, &["commit", "-qm", "repaired"]);
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&all[0].branch));
    assert_eq!(runs(&lab), 6);
}

/// What holds a test back is asked before each run of it, not once for a branch.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_guard_is_asked_before_every_run_of_the_test() {
    let lab = Lab::new();
    tabs(&lab, &[("bad", "b\n")]).await;
    let asked = lab.mark("asked");
    lab.w.guard(&format!("echo >> '{asked}'"));
    lab.authorise(json!({"gate": counted(&lab, "test ! -f bad.txt")}));
    lab.run().await;
    assert_eq!(runs(&lab), 3, "the branch, the target alone, the branch");
    let asked = std::fs::read_to_string(asked).unwrap();
    assert_eq!(asked.lines().count(), 3);
}

/// What the daily report lists as wrong.
async fn went_wrong(lab: &Lab) -> Vec<String> {
    let query = Query::of(Some("projectId=proj"));
    let s = &lab.w.supervisor;
    let reply = s.report_get(Some(&lab.w.token), &query).await;
    let view: Value = serde_json::from_slice(&reply.body).unwrap();
    let all = view["page"]["sections"].as_array().unwrap();
    let wrong = all.iter().find(|s| s["id"] == "wrong").unwrap();
    serde_json::from_value(wrong["lines"].clone()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_report_names_a_blamed_branch_and_a_red_target() {
    for (gate, wanted) in [
        ("test ! -f bad.txt", "marvin/tab/bad: the gate failed twice"),
        ("false", "integration fails its own test"),
    ] {
        let lab = Lab::new();
        tabs(&lab, &[("bad", "b\n")]).await;
        lab.authorise(json!({"gate": gate}));
        lab.run().await;
        let lines = went_wrong(&lab).await;
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(wanted), "{lines:?}");
    }
}

// ── groups (6.3) ────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_group_is_tested_once_and_the_target_moves_to_what_was_tested() {
    let lab = Lab::new();
    let all = tabs(&lab, &[("a", "a\n"), ("b", "b\n"), ("c", "c\n")]).await;
    lab.authorise(json!({"gate": counted(&lab, "true"), "group": 3}));
    let r = lab.run().await;
    assert_eq!(
        r.merged,
        all.iter().map(|t| t.branch.clone()).collect::<Vec<_>>()
    );
    assert_eq!(runs(&lab), 1);
    let tested = std::fs::read_to_string(lab.mark("passed")).unwrap();
    assert_eq!(tested.trim(), lab.tip("integration"));
    // Each branch is its own merge commit, and its record names that one.
    for tab in &all {
        let commit = lab.record(&tab.branch)["commit"].clone();
        let second = git(
            &lab.repo(),
            &["rev-parse", &format!("{}^2", commit.as_str().unwrap())],
        );
        assert_eq!(second, lab.tip(&tab.branch));
    }
}

/// The project's own command says which branch it was. What it says decides who
/// is tested alone, and never who is bad.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_named_culprit_is_tested_alone_and_a_wrong_name_harms_nobody() {
    for named in ["bad", "c"] {
        let lab = Lab::new();
        let files = [("a", "1\n"), ("bad", "2\n"), ("c", "3\n"), ("d", "4\n")];
        let all = tabs(&lab, &files).await;
        let culprit =
            format!("printf '%s\\n' \"$MARVIN_MERGE_BRANCHES\" | cut -d' ' -f1 | grep '/{named}'");
        lab.authorise(
            json!({"gate": counted(&lab, "test ! -f bad.txt"), "group": 4, "culprit": culprit}),
        );
        settled(&lab).await;
        assert_eq!(
            files_of(&lab, "integration"),
            ["a.txt", "c.txt", "d.txt", "readme.txt"],
            "{named}: {}",
            lab.w.dump()
        );
        for tab in &all {
            let failed = lab.record(&tab.branch)["status"] == "failed";
            assert_eq!(failed, tab.session == "sess-bad", "{named}");
        }
        if named == "bad" {
            // The four, the target, the three, and the culprit twice.
            assert_eq!(runs(&lab), 5);
        }
    }
}

/// Two branches of a group that conflict with each other: the second waits for
/// the next round and is told then, as if it had come alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_conflict_inside_a_group_takes_only_the_second_out() {
    let lab = Lab::new();
    let a = lab.tab("a", &[("same.txt", "a\n")], WIDE).await;
    let b = lab.tab("b", &[("same.txt", "b\n")], WIDE).await;
    let c = lab.tab("c", &[("c.txt", "c\n")], WIDE).await;
    lab.authorise(json!({"gate": counted(&lab, "true"), "group": 3}));
    let merged = settled(&lab).await;
    assert!(
        merged.contains(&a.branch) && merged.contains(&c.branch),
        "{merged:?}"
    );
    assert_eq!(said(&lab.record(&b.branch)), ("skipped", "conflict"));
    assert_eq!(runs(&lab), 1);
}

// ── several targets (6.2) ───────────────────────────────────────────────────

/// A tab cut from `line`, as when the main checkout is on it.
async fn tab_from(lab: &Lab, line: &str, name: &str) -> Tab {
    let on = git(&lab.repo(), &["symbolic-ref", "--short", "HEAD"]);
    git(&lab.repo(), &["checkout", "-q", line]);
    let file = format!("{name}.txt");
    let tab = lab.tab(name, &[(&file, "x\n")], WIDE).await;
    git(&lab.repo(), &["checkout", "-q", &on]);
    tokio::time::sleep(Duration::from_millis(5)).await;
    tab
}

fn two_targets(lab: &Lab) {
    git(&lab.repo(), &["branch", "line"]);
    let seen = |name: &str| format!("echo {name} >> '{}'", lab.mark("which"));
    lab.authorise(json!({"gate": seen("integration"), "takes": ["main"], "carries": ["line"]}));
    lab.proposal(json!({"target": "line", "gate": seen("line"), "validForHours": 2}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_branch_goes_to_the_line_it_was_cut_from() {
    let lab = Lab::new();
    two_targets(&lab);
    git(&lab.repo(), &["branch", "elsewhere"]);
    tab_from(&lab, "main", "feature").await;
    tab_from(&lab, "line", "fix").await;
    let lost = tab_from(&lab, "elsewhere", "lost").await;
    settled(&lab).await;
    assert_eq!(files_of(&lab, "line"), ["fix.txt", "readme.txt"]);
    // The fix came over with the line, as a merge commit of the line's tip.
    assert_eq!(
        files_of(&lab, "integration"),
        ["feature.txt", "fix.txt", "readme.txt"]
    );
    let carried = git(&lab.repo(), &["rev-parse", "integration^2"]);
    assert_eq!(carried, lab.tip("line"));
    let ran = std::fs::read_to_string(lab.mark("which")).unwrap();
    assert_eq!(ran.matches("line").count(), 1, "{ran}");
    assert_eq!(said(&lab.record(&lost.branch)), ("skipped", "no-target"));
    for line in lab.argv().lines().filter(|l| l.starts_with("update-ref")) {
        assert!(
            line.contains("refs/heads/integration ") || line.contains("refs/heads/line "),
            "{line}"
        );
    }
}

/// The end of one target leaves the other, and what was cut from the ended one
/// does not slip into the one that is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_target_ends_without_the_other_and_keeps_its_branches() {
    for how in ["expired", "revoked"] {
        let lab = Lab::new();
        two_targets(&lab);
        tab_from(&lab, "main", "feature").await;
        let fix = tab_from(&lab, "line", "fix").await;
        if how == "expired" {
            let hours = 3 * 3_600_000;
            lab.w
                .ahead
                .0
                .fetch_add(hours, std::sync::atomic::Ordering::SeqCst);
        } else {
            assert!(lab.w.supervisor.revoke_target(PROJECT, "line"));
        }
        settled(&lab).await;
        assert_eq!(files_of(&lab, "line"), ["readme.txt"], "{how}");
        assert_eq!(
            files_of(&lab, "integration"),
            ["feature.txt", "readme.txt"],
            "{how}"
        );
        assert_eq!(said(&lab.record(&fix.branch)), ("skipped", "no-target"));
        let view = lab.w.supervisor.merge_view(PROJECT);
        assert_eq!(view["authorisations"].as_array().unwrap().len(), 1);
        assert_eq!(view["authorisation"]["target"], "integration");
        assert_eq!(
            (&view["ended"]["why"], &view["ended"]["target"]),
            (&json!(how), &json!("line"))
        );
    }
}

/// The user ends one target while the other one's test runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_revoke_ends_only_the_test_of_its_own_target() {
    let lab = Lab::new();
    git(&lab.repo(), &["branch", "line"]);
    let done = lab.mark("done");
    lab.authorise(json!({"gate": format!("sleep 2; touch '{done}'"), "takes": ["main"]}));
    lab.proposal(json!({"target": "line"}));
    let tab = tab_from(&lab, "main", "feature").await;
    lab.w.runtime.ensure();
    lab.gate_stage().await;
    assert!(lab.w.supervisor.revoke_target(PROJECT, "line"));
    lab.w
        .until("merged", || lab.record(&tab.branch)["status"] == "merged")
        .await;
    assert!(Path::new(&done).exists());
    assert_eq!(lab.lines("merge.gate").len(), 1);
}

#[test]
fn what_a_proposal_may_ask_for() {
    let ask = |extra: Value| {
        let mut p = json!({"target": "integration", "gate": "true"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        marvin_supervisor::merge::check_merge_proposal(&p)
    };
    let script = |files: Value| json!({"scripts": [{"path": "s.sh", "files": files}]});
    for good in [
        json!({}),
        json!({"group": 20}),
        json!({"takes": ["main"], "carries": ["line"]}),
        json!({"culprit": "echo a"}),
        script(json!(["notes/list.md", "log/**"])),
    ] {
        assert!(ask(good.clone()).is_ok(), "{good}");
    }
    for bad in [
        json!({"group": 0}),
        json!({"group": 21}),
        json!({"group": 1.5}),
        json!({"takes": "main"}),
        json!({"takes": ["-x"]}),
        json!({"carries": ["marvin/tab/x"]}),
        json!({"carries": ["integration"]}),
        json!({"culprit": ""}),
        json!({"scripts": [{"path": "s.sh"}]}),
        script(json!([])),
        script(json!(["**"])),
        script(json!(["*"])),
        script(json!(["../x"])),
        script(json!(["/etc/hosts"])),
        script(json!([".git/config"])),
    ] {
        assert!(ask(bad.clone()).is_err(), "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lines_that_carry_each_other_are_refused() {
    let lab = Lab::new();
    git(&lab.repo(), &["branch", "line"]);
    lab.authorise(json!({"carries": ["line"], "takes": ["main"]}));
    let ask = |extra: Value| {
        let mut p = json!({"target": "line", "gate": "true", "validForHours": 1});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        lab.w.supervisor.approve_merge(PROJECT, &p)
    };
    let why = ask(json!({"carries": ["integration"]})).unwrap_err();
    assert!(why.contains("circle"), "{why}");
    let why = ask(json!({"takes": ["main"]})).unwrap_err();
    assert!(why.contains("integration"), "{why}");
    assert!(ask(json!({})).is_ok());
}

// ── conflict scripts (6.4) ──────────────────────────────────────────────────

const LIST: &str = "notes/list.md";
/// Keeps both sides of every conflict.
const BOTH_SIDES: &str = "#!/bin/sh\nfor f in \"$@\"; do\ngrep -v -e '^<<<<<<<' -e '^=======' -e '^>>>>>>>' \"$f\" > \"$TMPDIR/new\" && cat \"$TMPDIR/new\" > \"$f\"\ndone\n";

/// Two tabs that add a line at the same place, and `script` for that file.
async fn listed(script: &str, extra: Value) -> (Lab, Tab, Tab) {
    let lab = Lab::new();
    commit_to(&lab, "main", LIST, "first\n");
    commit_to(&lab, "main", "tools/both.sh", script);
    git(&lab.repo(), &["branch", "-f", "integration", "main"]);
    let a = lab.tab("a", &[(LIST, "first\nfrom a\n")], WIDE).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let b = lab.tab("b", &[(LIST, "first\nfrom b\n")], WIDE).await;
    let mut p = json!({"gate": counted(&lab, "true"), "scripts": [
        {"path": "tools/both.sh", "files": [LIST], "digest": text_digest(script)}]});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    lab.authorise(p);
    (lab, a, b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approved_script_settles_a_listed_conflict_and_the_result_is_tested() {
    for group in [1, 2] {
        let (lab, a, b) = listed(BOTH_SIDES, json!({"group": group})).await;
        let merged = settled(&lab).await;
        assert_eq!(merged, [a.branch, b.branch], "{group}: {}", lab.w.dump());
        let list = git(&lab.repo(), &["show", &format!("integration:{LIST}")]);
        assert_eq!(list, "first\nfrom a\nfrom b", "{group}");
        assert_eq!(runs(&lab), if group == 1 { 2 } else { 1 });
        let lines = lab.lines("merge.script");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0]["reason"]
                .as_str()
                .unwrap()
                .contains("tools/both.sh")
        );
        lab.argv_is_safe();
    }
}

/// The conflict goes back to the tab, and no script made anything of it.
async fn sent_back(lab: &Lab, a: &Tab, b: &Tab, what: &str) {
    settled(lab).await;
    assert_eq!(lab.record(&a.branch)["status"], "merged", "{what}");
    let record = lab.record(&b.branch);
    assert_eq!(said(&record), ("skipped", "conflict"), "{what}: {record}");
    let list = git(&lab.repo(), &["show", &format!("integration:{LIST}")]);
    assert_eq!(list, "first\nfrom a", "{what}");
    assert!(lab.scratch().is_empty(), "{what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_that_changed_or_does_not_list_the_file_is_not_run() {
    let (lab, a, b) = listed(BOTH_SIDES, json!({})).await;
    // The new text would settle it too, and nobody approved it.
    let changed = format!("{BOTH_SIDES}true\n");
    commit_to(&lab, "main", "tools/both.sh", &changed);
    sent_back(&lab, &a, &b, "changed").await;

    let other = json!({"scripts": [{"path": "tools/both.sh", "files": ["other/**"],
        "digest": text_digest(BOTH_SIDES)}]});
    let (lab, a, b) = listed(BOTH_SIDES, other).await;
    sent_back(&lab, &a, &b, "not listed").await;
    assert_eq!(lab.lines("merge.script"), Vec::<Value>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_that_fails_or_leaves_a_marker_sends_the_branch_back() {
    for script in [
        "#!/bin/sh\nexit 3\n",
        "#!/bin/sh\ntrue\n",
        "#!/bin/sh\nrm \"$1\"\n",
        "#!/bin/sh\nrm \"$1\"; ln -s /etc/hosts \"$1\"\n",
    ] {
        let (lab, a, b) = listed(script, json!({})).await;
        sent_back(&lab, &a, &b, script).await;
        assert_eq!(runs(&lab), 1, "{script}");
    }
}

/// It does its work, and also changes something it was not asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_that_changes_another_file_fails_the_pass_and_is_put_aside() {
    for extra in [
        "echo x >> readme.txt",
        "echo x > new.txt",
        "rm readme.txt",
        "printf 'hidden/\\n' > .gitignore; mkdir hidden; echo x > hidden/x",
    ] {
        let script = format!("{BOTH_SIDES}{extra}\n");
        let (lab, a, b) = listed(&script, json!({})).await;
        let r = lab.run().await;
        assert_eq!(r.merged, std::slice::from_ref(&a.branch));
        assert_eq!(r.stopped.as_deref(), Some("conflict-script"), "{extra}");
        let lines = lab.lines("merge.script-refused");
        assert_eq!(lines.len(), 1, "{extra}: {}", lab.w.dump());
        let scripts = lab.w.supervisor.merge_view(PROJECT)["authorisation"]["scripts"].clone();
        assert!(scripts[0]["stopped"]["why"].is_string(), "{scripts}");
        let wrong = went_wrong(&lab).await;
        assert_eq!(wrong.len(), 1, "{extra}: {wrong:?}");
        assert!(wrong[0].contains("tools/both.sh was stopped"), "{wrong:?}");
        // From then on the conflict is the tab's again.
        sent_back(&lab, &a, &b, extra).await;
        assert_eq!(lab.lines("merge.script-refused").len(), 1, "{extra}");
    }
}

/// What it may not reach. Each try writes down in the listed file whether it
/// got through, so that the merged file tells.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_script_reaches_nothing_but_the_scratch_copy() {
    let out = tempfile::tempdir().unwrap();
    let out = out.path().canonicalize().unwrap();
    let outside = out.join("outside").display().to_string();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tries = format!(
        "{BOTH_SIDES}f=\"$1\"\n\
         try() {{ name=$1; shift; if \"$@\" >/dev/null 2>&1; then echo \"$name yes\" >> \"$f\"; else echo \"$name no\" >> \"$f\"; fi; }}\n\
         try outside sh -c 'echo x > {outside}'\n\
         try git git status\n\
         try gitfile sh -c 'echo x > .git'\n\
         try network /usr/bin/nc -z -G 1 127.0.0.1 {port}\n\
         try data sh -c 'cat ../../../supervisor/*/merge.json'\n\
         try listdata ls ../../../supervisor\n\
         try environment sh -c 'env | grep -E \"^(MARVIN|CARGO|USER|SSH)\"'\n\
         try temp sh -c 'echo x > \"$TMPDIR/x\"'\n"
    );
    let (lab, a, b) = listed(&tries, json!({})).await;
    assert_eq!(
        settled(&lab).await,
        [a.branch, b.branch],
        "{}",
        lab.w.dump()
    );
    let list = git(&lab.repo(), &["show", &format!("integration:{LIST}")]);
    let tried: Vec<&str> = list.lines().skip(3).collect();
    assert_eq!(
        tried,
        [
            "outside no",
            "git no",
            "gitfile no",
            "network no",
            "data no",
            "listdata no",
            "environment no",
            "temp yes"
        ]
    );
    assert!(!Path::new(&outside).exists());
}

/// The card shows the text the user approves, and the click approves that text
/// and no later one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_card_shows_a_scripts_text_and_the_click_is_for_that_text() {
    let lab = Lab::new();
    commit_to(&lab, "main", "tools/both.sh", BOTH_SIDES);
    lab.w.start_supervisor(json!({}));
    let ask = json!({"projectId": PROJECT, "action": "propose", "target": "integration",
        "gate": "true", "scripts": [{"path": "tools/both.sh", "files": [LIST]}]});
    let post = async |body: &Value| {
        let s = &lab.w.supervisor;
        s.merge_post(Some(&lab.w.token), Hand::User, body.to_string().as_bytes())
            .await
    };
    assert_eq!(post(&ask).await.status, 200);
    let card = lab.w.supervisor.open_inbox(PROJECT)[0].clone();
    let shown = &card["queue"]["proposal"]["scripts"][0];
    assert_eq!(shown["text"], BOTH_SIDES);
    let summary = card["rawAct"]["summary"].as_str().unwrap();
    assert!(
        summary.contains("tools/both.sh") && summary.contains(LIST),
        "{summary}"
    );

    commit_to(&lab, "main", "tools/both.sh", "#!/bin/sh\nexit 0\n");
    let click = json!({"projectId": PROJECT, "id": card["id"], "actionId": "approve"});
    let click = async || {
        let s = &lab.w.supervisor;
        s.inbox_post(Some(&lab.w.token), Hand::User, click.to_string().as_bytes())
            .await
            .status
    };
    assert_ne!(click().await, 200);
    assert!(lab.w.supervisor.active_authorisation(PROJECT).is_none());
    commit_to(&lab, "main", "tools/both.sh", BOTH_SIDES);
    assert_eq!(click().await, 200);
    let auth = lab.w.supervisor.active_authorisation(PROJECT).unwrap();
    assert_eq!(auth["scripts"][0]["digest"], text_digest(BOTH_SIDES));
    assert!(auth["scripts"][0]["text"].is_null());

    let mut missing = ask.clone();
    missing["scripts"][0]["path"] = "tools/none.sh".into();
    assert_eq!(post(&missing).await.status, 400);
}

/// A merged branch is reclaimed while a pass reads the list. Its record keeps
/// saying that it was merged.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_branch_that_goes_while_it_is_looked_at_keeps_its_record() {
    let lab = Lab::new();
    let tab = &tabs(&lab, &[("a", "a\n")]).await[0];
    lab.authorise(json!({}));
    assert_eq!(lab.run().await.merged, std::slice::from_ref(&tab.branch));
    lab.put("lose", &format!("{} {}\n", tab.dir.display(), tab.branch));
    lab.run().await;
    assert!(!Path::new(&lab.mark("lose")).exists());
    assert!(!tab.dir.exists());
    assert_eq!(said(&lab.record(&tab.branch)), ("merged", "merged"));
}

// ── a priority branch (6.5) ─────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_priority_branch_goes_first_and_alone() {
    let lab = Lab::new();
    let all = tabs(&lab, &[("a", "a\n"), ("b", "b\n"), ("c", "c\n")]).await;
    let seen = lab.mark("seen");
    lab.authorise(json!({"group": 3,
        "gate": format!("ls a.txt b.txt c.txt 2>/dev/null | tr '\\n' ' ' >> '{seen}'; echo >> '{seen}'")}));
    let mark = async |hand| {
        let body = json!({"projectId": PROJECT, "action": "priority",
            "branch": all[2].branch})
        .to_string();
        let s = &lab.w.supervisor;
        s.merge_post(Some(&lab.w.token), hand, body.as_bytes())
            .await
            .status
    };
    assert_eq!(mark(Hand::Unkeyed).await, 403);
    // Not over the route, which would start a pass beside this one.
    let s = &lab.w.supervisor;
    s.set_priority(PROJECT, &all[2].branch, true).unwrap();
    let view = lab.w.supervisor.merge_view(PROJECT);
    assert_eq!(view["priority"][0]["branch"], all[2].branch.as_str());
    let r = lab.run().await;
    assert_eq!(
        r.merged,
        [&all[2], &all[0], &all[1]].map(|t| t.branch.clone())
    );
    let seen = std::fs::read_to_string(seen).unwrap();
    let seen: Vec<&str> = seen.lines().map(str::trim).collect();
    assert_eq!(seen, ["c.txt", "a.txt b.txt c.txt"]);
    // Merged, it is a priority no more.
    assert_eq!(lab.w.supervisor.merge_view(PROJECT)["priority"], json!([]));
}

// ── the end of a pass in the middle of a group ──────────────────────────────

/// A stop while the records of a moved group are written closes no more tabs,
/// and names every branch that is in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_during_the_move_of_a_group_loses_no_record() {
    let lab = Lab::new();
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    let all = tabs(&lab, &[("a", "a\n"), ("b", "b\n")]).await;
    lab.authorise(json!({"group": 2}));
    lab.put("slow", "merge --ff-only");
    let (r, _) = tokio::join!(lab.run(), lab.stop_when_it_runs());
    assert_eq!(r.merged.len(), 2);
    assert_eq!(r.stopped.as_deref(), Some("emergency-stop"));
    for tab in &all {
        let record = lab.record(&tab.branch);
        assert_eq!(said(&record), ("merged", "merged"));
        assert!(record["tab"].as_str().unwrap().contains("left open"));
    }
    lab.nothing_locked("group");
}

/// Killed between the move and the records: the next pass finds the move
/// written down, says what was merged and closes the tab, without a test.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_move_that_a_killed_pass_made_is_finished_by_the_next() {
    let mut lab = Lab::new();
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    let tab = &tabs(&lab, &[("a", "a\n")]).await[0];
    lab.authorise(json!({"gate": counted(&lab, "true")}));
    // Predict, add, merge, move.
    lab.put("kill", "4");
    lab.put("kill-after", "");
    let child = lab.mark("child");
    tokio::select! {
        r = lab.run() => panic!("{r:?}"),
        () = lab.w.until("the move", || Path::new(&child).exists()) => {}
    }
    assert!(lab.repo().join("a.txt").exists(), "{}", lab.argv());
    assert_ne!(lab.record(&tab.branch)["status"], "merged");
    lab.state = Arc::default();
    lab.run().await;
    let record = lab.record(&tab.branch);
    assert_eq!(said(&record), ("merged", "merged"));
    assert_eq!(record["tab"], "tab closed (branch kept)");
    assert_eq!(runs(&lab), 1);
}

// ── what changed while a test ran, or while a tested commit waited ──────────

/// A test that waits for a file beside the repository.
fn until_put(lab: &Lab, name: &str) -> String {
    counted(
        lab,
        &format!("while [ ! -f '{}' ]; do sleep 0.05; done", lab.mark(name)),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_set_while_the_test_runs_keeps_that_branch_and_no_other() {
    let lab = Lab::new();
    let all = tabs(&lab, &[("a", "a\n"), ("b", "b\n")]).await;
    lab.authorise(json!({"group": 2, "gate": until_put(&lab, "go")}));
    let (first, ()) = tokio::join!(lab.run(), async {
        lab.gate_stage().await;
        let s = &lab.w.supervisor;
        s.hold_branch(PROJECT, &all[0].branch, "wait for the schema")
            .unwrap();
        lab.put("go", "");
    });
    let mut merged = first.merged;
    merged.extend(settled(&lab).await);
    assert_eq!(merged, std::slice::from_ref(&all[1].branch));
    let held = lab.record(&all[0].branch);
    assert_eq!(said(&held), ("held", "supervisor-hold"), "{held}");
    assert_eq!(files_of(&lab, "integration"), ["b.txt", "readme.txt"]);
    let dropped = lab.lines("merge.retry");
    assert!(
        dropped.iter().any(|l| {
            let reason = l["reason"].as_str().unwrap();
            l["reasonCode"] == "supervisor-hold" && reason.contains("wait for the schema")
        }),
        "{dropped:?}"
    );
    assert!(lab.scratch().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_test_that_ends_after_the_window_waits_for_the_next_one() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("infra/a.txt", "a\n")], WIDE).await;
    lab.at_hour(5);
    lab.authorise(json!({"gate": until_put(&lab, "go"), "holds": [
        {"pathGlob": "infra/**", "window": {"from": "22:00", "to": "06:00"}}]}));
    let tip = lab.tip("integration");
    let (first, ()) = tokio::join!(lab.run(), async {
        lab.gate_stage().await;
        lab.at_hour(8);
        lab.put("go", "");
    });
    assert!(first.merged.is_empty(), "outside the window");
    let waits = lab.record(&tab.branch);
    assert_eq!(said(&waits), ("waiting", "window"), "{waits}");
    let reason = waits["reason"].as_str().unwrap();
    assert!(reason.contains("22:00–06:00"), "{reason}");
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.tip("integration"), tip);
    lab.at_hour(23);
    assert_eq!(lab.run().await.merged, [tab.branch]);
    assert_eq!(runs(&lab), 1, "the tested commit was taken");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hold_drops_a_tested_commit_that_waits() {
    let lab = Lab::new();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    std::fs::write(lab.repo().join("readme.txt"), "being written\n").unwrap();
    lab.authorise(json!({"target": "main"}));
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(said(&lab.record(&tab.branch)), ("waiting", "checkout-busy"));
    let s = &lab.w.supervisor;
    s.hold_branch(PROJECT, &tab.branch, "not yet").unwrap();
    git(&lab.repo(), &["checkout", "-q", "readme.txt"]);
    let tip = lab.tip("main");
    assert!(lab.run().await.merged.is_empty());
    assert_eq!(lab.tip("main"), tip);
    assert_eq!(said(&lab.record(&tab.branch)), ("held", "supervisor-hold"));
    assert!(lab.scratch().is_empty());
    s.release_own_hold(PROJECT, &tab.branch).unwrap();
    assert_eq!(lab.run().await.merged, [tab.branch]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_secret_a_test_prints_is_masked_wherever_it_is_kept() {
    let lab = Lab::new();
    let tab = lab.tab("bad", &[("bad.txt", "b\n")], WIDE).await;
    let secret = format!("sk-ant-api03-{}", "a1".repeat(18));
    let half = secret.split_at(12);
    lab.authorise(json!({"gate": format!(
        "test ! -f bad.txt || {{ printf 'key %s%s\\n' '{}' '{}'; exit 1; }}", half.0, half.1)}));
    lab.run().await;
    let record = lab.record(&tab.branch);
    assert_eq!(said(&record).0, "failed", "{record}");
    assert!(record.to_string().contains("key "), "{record}");
    let kept = lab.w.supervisor.dir(PROJECT).unwrap();
    for file in std::fs::read_dir(kept).unwrap().flatten() {
        let text = std::fs::read(file.path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        assert!(!text.contains(&secret), "{:?}", file.path());
    }
}
