//! A card about branches counts for the commits it was made on (ADR-0109).

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_trees::merge_request::MergeRequestInput;
use marvin_trees::seen::{Purpose, Seen};
use marvin_trees::worktrees::{Record, text};

async fn finished(repo: &Repo, name: &str) -> Record {
    let tab = repo.tab(name, Some(name)).await;
    commit_in(text(&tab, "path"), &format!("{name}.txt"), "x\n");
    repo.close(name);
    tab
}

async fn seen(repo: &Repo, tabs: &[&Record], purpose: Purpose) -> Seen {
    let slugs: Vec<String> = tabs.iter().map(|t| text(t, "slug").to_string()).collect();
    repo.seen(&repo.dir, Some(&slugs), purpose).await.unwrap()
}

#[tokio::test]
async fn it_is_read_back_as_it_was_written() {
    let repo = Repo::new();
    let a = finished(&repo, "a").await;
    for purpose in [Purpose::Integrate, Purpose::Discard] {
        let now = seen(&repo, &[&a], purpose).await;
        assert_eq!(Seen::read(&now.value()), Some(now.clone()));
        assert!(now.changes(&now).is_empty());
    }
    let mut half = seen(&repo, &[&a], Purpose::Integrate).await.value();
    half["branches"][text(&a, "slug")]["tip"].take();
    assert_eq!(Seen::read(&half), None);
}

#[tokio::test]
async fn a_merge_takes_the_commit_that_was_seen_or_none() {
    let repo = Repo::new();
    let a = finished(&repo, "a").await;
    let was = seen(&repo, &[&a], Purpose::Integrate).await;
    commit_in(text(&a, "path"), "later.txt", "x\n");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let slug = text(&a, "slug");
    let out = repo.merge_as_seen(&repo.dir, slug, Some(&was)).await;
    assert!(!out.ok, "{}", out.message);
    assert!(out.message.contains(text(&a, "branch")) && out.message.contains("moved"));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    let now = seen(&repo, &[&a], Purpose::Integrate).await;
    let out = repo.merge_as_seen(&repo.dir, slug, Some(&now)).await;
    assert!(out.ok, "{}", out.message);
    assert!(exists(repo.path("later.txt")));
}

#[tokio::test]
async fn a_merge_goes_into_the_branch_and_commit_that_were_seen() {
    let repo = Repo::new();
    let a = finished(&repo, "a").await;
    let slug = text(&a, "slug");
    let was = seen(&repo, &[&a], Purpose::Integrate).await;
    repo.git(&["checkout", "-qb", "side"]);
    let out = repo.merge_as_seen(&repo.dir, slug, Some(&was)).await;
    assert!(!out.ok && out.message.contains("on side and not on main"));
    repo.git(&["checkout", "-q", "main"]);
    repo.commit("own.txt", "x\n");
    let out = repo.merge_as_seen(&repo.dir, slug, Some(&was)).await;
    assert!(
        !out.ok && out.message.contains("main moved"),
        "{}",
        out.message
    );
    assert!(!exists(repo.path("a.txt")));
}

#[tokio::test]
async fn merging_all_takes_those_that_were_seen_one_after_the_other() {
    let repo = Repo::new();
    let a = finished(&repo, "a").await;
    let b = finished(&repo, "b").await;
    let was = seen(&repo, &[&a, &b], Purpose::Integrate).await;
    let late = finished(&repo, "late").await;
    let out = repo.merge_all_as_seen(&repo.dir, Some(&was)).await.unwrap();
    assert_eq!(out.merged.len(), 2, "{}", out.message);
    let left: Vec<_> = out.skipped.iter().map(|s| s.slug.as_str()).collect();
    assert_eq!(left, [text(&late, "slug")]);
    assert!(!exists(repo.path("late.txt")));
}

#[tokio::test]
async fn a_merge_request_takes_the_commits_that_were_seen_or_none() {
    let repo = Repo::new();
    let a = finished(&repo, "a").await;
    let was = seen(&repo, &[&a], Purpose::Integrate).await;
    commit_in(text(&a, "path"), "later.txt", "x\n");
    let ask = |seen: Seen| MergeRequestInput {
        slugs: vec![text(&a, "slug").to_string()],
        seen: Some(seen),
        ..MergeRequestInput::default()
    };
    let out = repo.prepare_merge_request(&repo.dir, ask(was)).await;
    let out = out.unwrap();
    assert!(!out.ok && out.summary.contains("moved"), "{}", out.summary);
    assert_eq!(repo.git(&["for-each-ref", "refs/heads/mr"]), "");
    let now = seen(&repo, &[&a], Purpose::Integrate).await;
    let out = repo.prepare_merge_request(&repo.dir, ask(now)).await;
    assert!(out.unwrap().ok);
}

#[tokio::test]
async fn work_that_was_not_seen_is_not_thrown_away() {
    let repo = Repo::new();
    let a = finished(&repo, "a").await;
    let (slug, path) = (text(&a, "slug"), text(&a, "path"));
    let mut was = seen(&repo, &[&a], Purpose::Discard).await;
    for (file, words) in [("n.txt", "one\n"), ("n.txt", "other\n"), ("a.txt", "y\n")] {
        write(path, file, words);
        let (gone, why) = repo
            .discard_as_seen(&repo.dir, slug, Some(&was))
            .await
            .unwrap();
        assert!(!gone && why.contains("uncommitted files"), "{why}");
        assert!(exists(path));
        was = seen(&repo, &[&a], Purpose::Discard).await;
    }
    commit_in(path, "later.txt", "x\n");
    let (gone, why) = repo
        .discard_as_seen(&repo.dir, slug, Some(&was))
        .await
        .unwrap();
    assert!(!gone && why.contains("moved"), "{why}");
    let now = seen(&repo, &[&a], Purpose::Discard).await;
    let (gone, why) = repo
        .discard_as_seen(&repo.dir, slug, Some(&now))
        .await
        .unwrap();
    assert!(gone, "{why}");
    assert!(!exists(path));
}
