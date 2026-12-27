//! `worktree-ports.test.ts` (ADR-0143). The line that tells the model its ports
//! belongs to the context package.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::fs;

use common::*;
use marvin_files::projects::add_project;
use marvin_trees::setup::{expand_port_refs, port_env, read_setup_config};
use marvin_trees::worktrees::{Record, SessionInput, list_worktrees, text};
use serde_json::{Value, json};

async fn tab_in(repo: &Repo, dir: &str, session: &str, replace: bool) -> Record {
    let input = SessionInput {
        session_id: session,
        title: Some(session),
        replace,
        ..SessionInput::default()
    };
    repo.create_session_worktree(dir, input).await.unwrap()
}

async fn tab(repo: &Repo, session: &str) -> Record {
    tab_in(repo, &repo.dir, session, false).await
}

fn base(rec: &Record) -> Option<u64> {
    rec.get("portBase").and_then(Value::as_u64)
}

fn bases(repo: &Repo) -> Vec<Option<u64>> {
    list_worktrees(&repo.dir).iter().map(base).collect()
}

#[tokio::test]
async fn gives_a_tab_a_block_below_the_ephemeral_range_and_keeps_it() {
    let repo = Repo::new();
    let rec = tab(&repo, "s1").await;
    let got = base(&rec).unwrap();
    assert_eq!(got % 10, 0);
    assert!(got > 3040 && got + 9 < 49152, "{got}");
    let path = text(&rec, "path");
    assert_eq!(repo.ensure_port_block(&repo.dir, path), Some(got));
    repo.reconcile(&repo.dir, later()).await.unwrap();
    assert_eq!(repo.ensure_port_block(&repo.dir, path), Some(got));
    assert_eq!(base(&tab(&repo, "s1").await), Some(got));
}

#[tokio::test]
async fn never_shares_a_block_between_tabs_made_together_in_one_project_or_two() {
    let repo = Repo::new();
    let (_root, other) = temp();
    init(&other);
    let data = marvin_base::paths::DataDir(repo.data.clone().into());
    add_project(&data, Some(&json!("one")), &repo.dir).unwrap();
    add_project(&data, Some(&json!("two")), &other).unwrap();
    let made = tokio::join!(
        tab_in(&repo, &repo.dir, "a", false),
        tab_in(&repo, &repo.dir, "b", false),
        tab_in(&repo, &other, "c", false),
        tab_in(&repo, &other, "d", false),
    );
    let all: BTreeSet<u64> = [&made.0, &made.1, &made.2, &made.3]
        .iter()
        .map(|r| base(r).unwrap())
        .collect();
    assert_eq!(all.len(), 4);
}

#[tokio::test]
async fn frees_the_block_when_the_record_goes() {
    let repo = Repo::new();
    let first = tab(&repo, "s1").await;
    tab(&repo, "s2").await;
    repo.close("s1");
    assert_ne!(
        base(&tab(&repo, "s3").await),
        base(&first),
        "closed, still on disk"
    );
    repo.discard_worktree(&repo.dir, text(&first, "slug"))
        .await
        .unwrap();
    assert_eq!(base(&tab(&repo, "s4").await), base(&first));
}

#[tokio::test]
async fn is_freed_by_a_sweep_too() {
    let repo = Repo::new();
    let first = tab(&repo, "s1").await;
    repo.close("s1");
    repo.sweep(&repo.dir, later()).await.unwrap();
    assert!(list_worktrees(&repo.dir).is_empty());
    assert_eq!(base(&tab(&repo, "s2").await), base(&first));
}

#[tokio::test]
async fn moves_with_a_tab_that_is_cut_a_fresh_tree() {
    let repo = Repo::new();
    let first = tab(&repo, "s1").await;
    let second = tab_in(&repo, &repo.dir, "s1", true).await;
    assert_eq!(base(&second), base(&first));
    assert_eq!(
        bases(&repo).iter().filter(|b| **b == base(&first)).count(),
        1
    );
}

#[tokio::test]
async fn gives_an_older_record_a_block_and_replaces_a_damaged_one() {
    let repo = Repo::new();
    let rec = tab(&repo, "s1").await;
    let registry = repo.path(".marvin/worktrees.json");
    for damaged in [
        None,
        Some(json!("3030")),
        Some(json!(3030)),
        Some(json!(80)),
        Some(json!(20001)),
        Some(json!(65530)),
    ] {
        let mut file: Value =
            serde_json::from_str(&fs::read_to_string(&registry).unwrap()).unwrap();
        for w in file["worktrees"].as_array_mut().unwrap() {
            let w = w.as_object_mut().unwrap();
            match &damaged {
                Some(v) => w.insert("portBase".into(), v.clone()),
                None => w.remove("portBase"),
            };
        }
        fs::write(&registry, file.to_string()).unwrap();
        assert_eq!(
            repo.ensure_port_block(&repo.dir, text(&rec, "path")),
            base(&rec),
            "{damaged:?}"
        );
        assert_eq!(bases(&repo), [base(&rec)]);
    }
}

#[tokio::test]
async fn gives_an_implementer_no_block_and_nothing_to_a_path_that_is_no_tab() {
    let repo = Repo::new();
    let implementer = repo.create_worktree(&repo.dir, "task").await.unwrap();
    assert_eq!(base(&implementer), None);
    assert_eq!(
        repo.ensure_port_block(&repo.dir, text(&implementer, "path")),
        None
    );
    assert_eq!(repo.ensure_port_block(&repo.dir, &repo.dir), None);
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn expands_only_the_two_literal_port_forms() {
    let rest = "${HOME} $MARVIN_PORT_BASE $(id) ${PATH}";
    let env = pairs(&[
        ("A", "${MARVIN_PORT_BASE}"),
        (
            "B",
            "http://localhost:${MARVIN_PORT_BASE+3}/x?${MARVIN_PORT_BASE+0}",
        ),
        ("C", rest),
    ]);
    assert_eq!(
        expand_port_refs(&env, Some(20010)),
        pairs(&[
            ("A", "20010"),
            ("B", "http://localhost:20013/x?20010"),
            ("C", rest)
        ])
    );
    assert_eq!(expand_port_refs(&env, None), pairs(&[("C", rest)]));
    assert_eq!(
        port_env(Some(20010)),
        [
            ("MARVIN_PORT_BASE", Some("20010".into())),
            ("MARVIN_PORT_COUNT", Some("10".into()))
        ]
    );
    assert_eq!(
        port_env(None),
        [("MARVIN_PORT_BASE", None), ("MARVIN_PORT_COUNT", None)]
    );
}

#[test]
fn drops_any_other_reference_to_a_marvin_variable() {
    let (_root, dir) = temp();
    write(
        &dir,
        ".marvin/worktree.json",
        &json!({"env": {
            "OK": "${MARVIN_PORT_BASE+9}",
            "TWO_DIGITS": "${MARVIN_PORT_BASE+10}",
            "MINUS": "${MARVIN_PORT_BASE-1}",
            "SPACE": "${MARVIN_PORT_BASE + 1}",
            "COUNT": "${MARVIN_PORT_COUNT}",
            "OTHER": "${MARVIN_DATA_DIR}",
            "OPEN": "${MARVIN_PORT_BASE",
            "MIXED": "${MARVIN_PORT_BASE}-${MARVIN_PORT_BASE*2}",
            "MARVIN_PORT_BASE": "1",
        }})
        .to_string(),
    );
    assert_eq!(
        read_setup_config(&dir).env,
        pairs(&[("OK", "${MARVIN_PORT_BASE+9}")])
    );
}
