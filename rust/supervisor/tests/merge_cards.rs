//! A card about branches is made on their commits (ADR-0109): what moved since
//! is said at the click, and nothing is merged or thrown away. The renewed card
//! takes the second click.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;
mod merge_lab;

use engine_world::*;
use marvin_supervisor::inbox::{Draft, build_raw_act};
use marvin_trees::worktrees::list_worktrees;
use marvin_turns::answer::Hand;
use merge_lab::git;
use merge_lab::*;
use serde_json::{Value, json};

const OPEN: As = As { open: true, ..WIDE };

fn lab() -> Lab {
    let lab = Lab::new();
    lab.w.start_supervisor(json!({"charter": CHARTER}));
    lab
}

fn slug(lab: &Lab, tab: &Tab) -> String {
    let all = list_worktrees(&lab.repo().display().to_string());
    let one = all.iter().find(|w| w["branch"] == tab.branch.as_str());
    one.unwrap()["slug"].as_str().unwrap().to_string()
}

fn commit(dir: &std::path::Path, file: &str) {
    std::fs::write(dir.join(file), "later\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", file]);
}

fn short(lab: &Lab, branch: &str) -> String {
    lab.tip(branch)[..10].to_string()
}

fn has(lab: &Lab, file: &str) -> bool {
    lab.repo().join(file).exists()
}

/// The supervisor proposes it, and this is the card.
async fn card(lab: &Lab, verb: &str, args: Value) -> Value {
    let said = lab.w.verbs().call(verb, &args).await;
    let mut all = lab.w.supervisor.open_inbox(PROJECT);
    all.retain(|i| i["act"]["type"] == "worktrees" || i["act"]["type"] == "close");
    all.pop().unwrap_or_else(|| panic!("no card: {said}"))
}

async fn merge_card(lab: &Lab, op: &str, tabs: &[&Tab]) -> Value {
    let slugs: Vec<String> = tabs.iter().map(|t| slug(lab, t)).collect();
    card(lab, "worktrees", json!({"op": op, "slugs": slugs})).await
}

async fn click(lab: &Lab, card: &Value) -> (u16, Value) {
    send(lab, card, json!({"actionId": "perform"})).await
}

async fn send(lab: &Lab, card: &Value, mut body: Value) -> (u16, Value) {
    body["projectId"] = PROJECT.into();
    body["id"] = card["id"].clone();
    let reply = lab
        .w
        .supervisor
        .inbox_post(Some(&lab.w.token), Hand::User, body.to_string().as_bytes())
        .await;
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

/// Refused as changed, and the card is open with what is so now.
async fn refused(lab: &Lab, card: &Value, why: &[&str]) -> Value {
    let (status, said) = click(lab, card).await;
    assert_eq!((status, &said["code"]), (409, &json!("changed")), "{said}");
    let now = lab
        .w
        .supervisor
        .inbox_item(PROJECT, card["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(now["state"], "open");
    assert_ne!(now["rawAct"], card["rawAct"]);
    let told = now["recommendation"]["text"].as_str().unwrap();
    for part in why {
        assert!(said["error"].as_str().unwrap().contains(part), "{said}");
        assert!(told.contains(part), "{told}");
    }
    now
}

async fn done(lab: &Lab, card: &Value) {
    let (status, said) = click(lab, card).await;
    assert_eq!(status, 200, "{said}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_branch_that_moved_after_the_card_is_not_merged() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let asked = merge_card(&lab, "merge", &[&tab]).await;
    let summary = asked["rawAct"]["summary"].as_str().unwrap().to_string();
    assert!(summary.contains(&short(&lab, &tab.branch)), "{summary}");
    let before = lab.tip("main");
    commit(&tab.dir, "later.txt");
    let now = refused(&lab, &asked, &[&tab.branch, "moved"]).await;
    assert_eq!(lab.tip("main"), before);
    let summary = now["rawAct"]["summary"].as_str().unwrap();
    assert!(summary.contains(&short(&lab, &tab.branch)), "{summary}");
    done(&lab, &now).await;
    assert!(has(&lab, "later.txt"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_did_not_move_goes_at_the_first_click() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let asked = merge_card(&lab, "merge", &[&tab]).await;
    let brings = json!([{"branch": tab.branch, "commits": 1, "filesChanged": 1}]);
    assert_eq!(asked["preview"]["branches"], brings, "{asked}");
    done(&lab, &asked).await;
    assert!(has(&lab, "a.txt"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_target_that_moved_or_was_left_is_asked_about_again() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let asked = merge_card(&lab, "merge", &[&tab]).await;
    commit(&lab.repo(), "own.txt");
    let now = refused(&lab, &asked, &["main moved"]).await;
    assert!(!has(&lab, "a.txt"));
    git(&lab.repo(), &["checkout", "-q", "integration"]);
    let now = refused(&lab, &now, &["on integration and not on main"]).await;
    let text = now["recommendation"]["text"].as_str().unwrap();
    assert!(!text.contains("moved"), "only the last change: {text}");
    done(&lab, &now).await;
    assert!(has(&lab, "a.txt"));
    assert!(!has(&lab, "own.txt"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn merge_all_takes_the_branches_of_the_card_and_no_other() {
    let lab = lab();
    lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    lab.tab("b", &[("b.txt", "b\n")], WIDE).await;
    let asked = merge_card(&lab, "merge-all", &[]).await;
    let late = lab.tab("late", &[("late.txt", "l\n")], WIDE).await;
    let now = refused(&lab, &asked, &[&late.branch, "is new"]).await;
    assert!(!has(&lab, "a.txt") && !has(&lab, "late.txt"));
    done(&lab, &now).await;
    assert!(has(&lab, "a.txt") && has(&lab, "b.txt") && has(&lab, "late.txt"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_request_is_made_of_the_commits_on_the_card() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let asked = merge_card(&lab, "prepare-mr", &[&tab]).await;
    commit(&tab.dir, "later.txt");
    let now = refused(&lab, &asked, &["moved"]).await;
    let made = || git(&lab.repo(), &["for-each-ref", "refs/heads/mr"]);
    assert_eq!(made(), "");
    done(&lab, &now).await;
    assert_ne!(made(), "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn work_that_came_after_the_card_is_not_thrown_away() {
    for verb in ["drop", "close"] {
        let lab = lab();
        let how = if verb == "drop" { WIDE } else { OPEN };
        let tab = lab.tab("a", &[("a.txt", "a\n")], how).await;
        let asked = if verb == "drop" {
            merge_card(&lab, "drop", &[&tab]).await
        } else {
            lab.w
                .state_edit(|s| s["delegation"][&tab.session] = "answer-questions".into());
            let args = json!({"marvinSessionId": tab.session, "worktree": "discard"});
            card(&lab, "close_session", args).await
        };
        std::fs::write(tab.dir.join("notes.txt"), "new\n").unwrap();
        let now = refused(&lab, &asked, &["uncommitted files", &tab.branch]).await;
        assert!(tab.dir.join("notes.txt").exists(), "{verb}");
        // The same file with other words is other work.
        std::fs::write(tab.dir.join("notes.txt"), "newer words\n").unwrap();
        let now = refused(&lab, &now, &["uncommitted files"]).await;
        commit(&tab.dir, "later.txt");
        let now = refused(&lab, &now, &["moved"]).await;
        assert!(tab.dir.join("later.txt").exists(), "{verb}");
        done(&lab, &now).await;
        assert!(!tab.dir.exists(), "{verb}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_a_tab_merges_the_commit_on_the_card() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], OPEN).await;
    lab.w
        .state_edit(|s| s["delegation"][&tab.session] = "answer-questions".into());
    let args = json!({"marvinSessionId": tab.session, "worktree": "merge"});
    let asked = card(&lab, "close_session", args).await;
    commit(&tab.dir, "later.txt");
    let now = refused(&lab, &asked, &["moved"]).await;
    assert!(!has(&lab, "a.txt"));
    let metas = lab.w.metas();
    let meta = metas
        .iter()
        .find(|m| m["marvinSessionId"] == tab.session.as_str());
    assert!(
        meta.unwrap().get("closedAt").is_none(),
        "the tab stays open"
    );
    done(&lab, &now).await;
    assert!(has(&lab, "later.txt"));
}

/// A card from before cards knew their commits asks once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_without_commits_is_renewed_and_not_done() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let slugs = [slug(&lab, &tab)];
    let mut draft = Draft::new(None, "integration", json!({}), "shadow");
    draft.raw_act = build_raw_act("worktrees.merge", &json!({"slugs": slugs}));
    draft.recommendation = json!({"actionId": "perform", "text": "Merge it"});
    draft.act = json!({"type": "worktrees", "op": "merge", "slugs": slugs});
    let old = lab.w.supervisor.add_inbox_item(PROJECT, draft).unwrap();
    let now = refused(&lab, &old, &["did not say which commits"]).await;
    assert!(!has(&lab, "a.txt"));
    done(&lab, &now).await;
    assert!(has(&lab, "a.txt"));
}

/// A second view, or a click that was on its way, still shows the card as it
/// was: what it answers is not what is on the card now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_click_on_an_older_state_of_the_card_does_nothing() {
    let lab = lab();
    let tab = lab.tab("a", &[("a.txt", "a\n")], WIDE).await;
    let asked = merge_card(&lab, "merge", &[&tab]).await;
    let before = lab.tip("main");
    commit(&tab.dir, "later.txt");
    let now = refused(&lab, &asked, &["moved"]).await;
    let answers = |card: &Value, action: &str| json!({"actionId": action, "digest": card["rawAct"]["digest"]});
    for action in ["perform", "dismiss"] {
        let (status, said) = send(&lab, &asked, answers(&asked, action)).await;
        assert_eq!((status, &said["code"]), (409, &json!("changed")), "{said}");
        assert_eq!(said["item"]["rawAct"], now["rawAct"], "{said}");
        assert_eq!(said["item"]["state"], "open");
        assert!(
            said["error"].as_str().unwrap().contains("changed"),
            "{said}"
        );
    }
    assert_eq!(lab.tip("main"), before);
    let odd = json!({"actionId": "perform", "digest": 7});
    assert_eq!(send(&lab, &now, odd).await.0, 400);
    let (status, said) = send(&lab, &now, answers(&now, "perform")).await;
    assert_eq!(status, 200, "{said}");
    assert!(has(&lab, "later.txt"));
}
