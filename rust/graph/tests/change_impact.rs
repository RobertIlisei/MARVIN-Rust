//! `change-impact.test.ts`, `changed-files.test.ts` and
//! `change-impact-large.test.ts`.

mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::*;
use marvin_graph::Graph;
use marvin_graph::cross::{Ref, RefKind, Report};
use marvin_graph::impact::{
    Change, ExternalCaller, Impact, change_impact, changed_files_on_branch, render,
};
use marvin_graph::read::{Resolver, god_nodes, parse_file};
use serde_json::{Value, json};

fn call(nid: &str, callee: &str, file: &str, location: &str) -> Value {
    json!({"caller_nid": nid, "callee": callee, "source_file": file, "source_location": location})
}

fn member(id: &str, label: &str, file: &str, community: u64, name: &str) -> Value {
    json!({"id": id, "label": label, "file_type": "code", "source_file": file, "community": community, "community_name": name})
}

fn seed() -> Project {
    let p = project();
    let billing = p.write("src/billing.ts", "// source\n");
    let api = p.write("src/api.ts", "// source\n");
    let jobs = p.write("src/jobs.ts", "// source\n");
    p.graph(&json!({"directed": false, "nodes": [
        {"id": "n_billing_file", "label": "billing.ts", "file_type": "code", "source_file": billing, "community": 1},
        member("n_charge", "charge()", &billing, 1, "Billing"),
        member("n_refund", "refund()", &billing, 1, "Billing"),
        member("n_route", "POST()", &api, 2, "HTTP routes"),
        member("n_nightly", "nightlyReconcile()", &jobs, 3, "Community 3"),
        {"id": "n_doc", "label": "BILLING.md", "file_type": "document", "source_file": p.path("docs/BILLING.md")},
    ], "links": []}));
    p.write(
        "graphify-out/cache/calls.json",
        &json!({"nodes": [], "edges": [], "raw_calls": [
            call("n_route", "charge", &api, "L12"),
            call("n_nightly", "charge", &jobs, "L40"),
            call("n_nightly", "refund", &jobs, "L41"),
            call("n_refund", "charge", &billing, "L7"),
        ]})
        .to_string(),
    );
    p
}

fn impact(p: &Project, files: &[&str]) -> Impact {
    let graph = p.engine();
    let index = graph
        .indexes
        .build(&graph.memo, &graph.env, &p.dir(), None)
        .expect("index");
    let doc = parse_file(&p.graph_file()).expect("graph");
    let god_ids: HashSet<String> = god_nodes(&doc)
        .expect("gods")
        .into_iter()
        .map(|g| g.id)
        .collect();
    let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
    change_impact(Change {
        work_dir: &p.dir(),
        nodes: doc.nodes().expect("nodes"),
        links: &doc.links,
        resolver: &Resolver::of(&doc),
        index: &index,
        files: &files,
        god_ids: &god_ids,
        text_root: &p.dir(),
        text_files: &[],
        defined: None,
    })
}

#[test]
fn reports_callers_outside_the_branch() {
    let p = seed();
    let r = impact(&p, &["src/billing.ts"]);
    assert_eq!(r.changed_symbols, 2);
    let got: Vec<String> = r
        .external
        .iter()
        .map(|c| format!("{}<-{}@{}", c.callee, c.label, c.file))
        .collect();
    assert_eq!(
        got,
        [
            "charge<-POST()@src/api.ts",
            "charge<-nightlyReconcile()@src/jobs.ts",
            "refund<-nightlyReconcile()@src/jobs.ts",
        ]
    );
    assert_eq!(r.internal_sites, 1);
    assert_eq!(r.communities.len(), 1);
    let c = &r.communities[0];
    assert_eq!(
        (c.id, c.name.as_deref(), c.symbols),
        (1.0, Some("Billing"), 2)
    );
    assert!(r.unindexed.is_empty());
}

#[test]
fn names_files_the_graph_does_not_know() {
    let p = seed();
    let r = impact(&p, &["src/billing.ts", "docs/BILLING.md", "README.md"]);
    assert_eq!(r.unindexed, ["README.md", "docs/BILLING.md"]);
    assert_eq!(r.changed_symbols, 2);
}

#[test]
fn a_placeholder_community_name_is_unnamed() {
    let p = seed();
    let r = impact(&p, &["src/jobs.ts"]);
    let c = &r.communities[0];
    assert_eq!((c.id, c.name.clone(), c.symbols), (3.0, None, 1));
}

#[test]
fn renders_callers_grouped_by_callee() {
    let p = seed();
    let text = render(
        &impact(&p, &["src/billing.ts"]),
        &Default::default(),
        Some("origin/main"),
        Some(30),
    );
    assert!(text.contains(
        "Branch vs origin/main: 1 file(s), 2 code symbol(s), 3 external caller(s), 1 internal call site(s)."
    ));
    assert!(text.contains(
        "  charge:\n    - POST() — src/api.ts:L12\n    - nightlyReconcile() — src/jobs.ts:L40"
    ));
    assert!(text.contains("  - Billing — 2 symbol(s)"));
}

#[test]
fn a_long_answer_has_the_first_of_each_list_and_every_number() {
    let caller = |callee: &str, file: String| ExternalCaller {
        callee: callee.into(),
        label: "someone()".into(),
        file,
        lines: vec!["L7".into()],
    };
    let mut external = vec![caller("alone", "src/one.ts".into())];
    external.extend((0..150).map(|i| caller("busy", format!("src/area{i}/screen{i}.ts"))));
    external.extend((0..90).map(|i| caller("tried", format!("src/area{i}/screen{i}.test.ts"))));
    let r = Impact {
        changed_files: vec!["src/core.ts".into()],
        changed_symbols: 3,
        external,
        mentioned: (0..60)
            .map(|i| caller("busy", format!("lib/part{i}.ts")))
            .collect(),
        god_nodes: (0..40).map(|i| format!("Hub{i}")).collect(),
        searched: 500,
        ..Impact::default()
    };
    let layers = Report {
        refs: (0..70)
            .map(|i| Ref {
                token: format!("SETTING_{i}"),
                kind: RefKind::Identifier,
                locations: (0..8).map(|n| format!("deploy/site{n}.yaml:{i}")).collect(),
                total: 90 - i,
            })
            .collect(),
        over: 12,
        ..Report::default()
    };
    let short = render(&r, &layers, None, None);
    assert!(short.len() < 8_600, "{}", short.len());
    let places: Vec<usize> = [
        "Shortened:",
        "Tests to run",
        "  busy:\n    - someone() — src/area0/screen0.ts:L7",
        " more of 241: ask again with `limit`: 200, or `files` for one part of the change",
        " in ",
        "`SETTING_69` (identifier) — deploy/site0.yaml:69, deploy/site1.yaml:69, deploy/site2.yaml:69 … +18",
        " more of 70: ask again with `limit`: 70",
        "12 more name(s) of the change were not looked for",
        "GOD NODES TOUCHED",
        " and 25 more",
    ]
    .iter()
    .map(|want| short.find(want).unwrap_or_else(|| panic!("{want}: {short}")))
    .collect();
    assert!(places.is_sorted(), "{places:?} {short}");
    let whole = render(&r, &layers, None, Some(200));
    assert!(!whole.contains("Shortened"));
    assert!(whole.contains("  … 41 more of 241") && whole.contains("SETTING_0"));
    assert!(whole.contains("lib/part59.ts") && whole.contains("Hub39"));
}

#[test]
fn a_cache_id_resolves_by_suffix_and_a_tie_does_not() {
    let p = project();
    p.graph(&json!({"nodes": [
        {"id": "apps_api_export_orderexportservice_orderexportservice_cancelorder", "label": "cancelOrder()"},
        {"id": "apps_api_export_orderexportservice_orderexportservice_archive", "label": "archive()"},
        {"id": "apps_web_routes_detail_detail_archive", "label": "archive() [web]"},
        {"id": "exact_id", "label": "Exact"},
    ], "links": []}));
    let resolver = Resolver::of(&parse_file(&p.graph_file()).expect("graph"));
    assert_eq!(resolver.label("exact_id"), Some("Exact"));
    assert_eq!(
        resolver.label("orderexportservice_orderexportservice_cancelorder"),
        Some("cancelOrder()")
    );
    assert_eq!(
        resolver.label("orderexportservice_orderexportservice_archive"),
        Some("archive()")
    );
    assert_eq!(resolver.label("archive"), None);
    assert_eq!(resolver.label("never_seen"), None);
}

fn repo() -> Project {
    let p = project();
    p.git_init();
    p.write("a.ts", "x");
    p.commit_all("init");
    p
}

fn many_files(p: &Project, count: usize) {
    let deep = format!("src/{}", "d".repeat(200));
    for i in 0..count {
        p.write(&format!("{deep}/{}{i}.ts", "f".repeat(200)), "");
    }
}

async fn changed(
    p: &Project,
    dir: &str,
    base: Option<&str>,
    max: usize,
) -> marvin_graph::impact::Branch {
    changed_files_on_branch(&p.env(), dir, base, max)
        .await
        .expect("diff")
}

const MAX: usize = marvin_graph::impact::MAX_FILES;

#[tokio::test]
async fn answers_when_the_list_is_over_a_megabyte() {
    let p = repo();
    many_files(&p, 3000);
    let r = changed(&p, &p.dir(), Some("main"), MAX).await;
    assert_eq!(r.files.len(), 3000);
    assert_eq!(r.note, None);
}

#[tokio::test]
async fn never_lists_tool_and_dependency_folders() {
    let p = repo();
    for d in [".marvin/backlog", "graphify-out", "node_modules/x"] {
        p.write(&format!("{d}/n.ts"), "");
    }
    p.write("b.ts", "");
    assert_eq!(
        changed(&p, &p.dir(), Some("main"), MAX).await.files,
        ["b.ts"]
    );
}

#[tokio::test]
async fn caps_the_list_and_says_so() {
    let p = repo();
    many_files(&p, 30);
    let r = changed(&p, &p.dir(), Some("main"), 10).await;
    assert_eq!(r.files.len(), 10);
    assert!(r.note.expect("note").contains("first 10 of 30"));
}

#[tokio::test]
async fn a_tab_worktree_is_diffed_against_its_working_line() {
    let p = repo();
    p.git(&["checkout", "-q", "-b", "dev"]);
    p.write("line.ts", "1");
    p.commit_all("line work");
    let tab = p.base().join("tab");
    p.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "tab/x",
        &tab.display().to_string(),
    ]);
    write(&tab.join("tab.ts"), "2");
    git(&tab, &["add", "-A"]);
    git(&tab, &["commit", "-qm", "tab work"]);
    let r = changed(&p, &tab.display().to_string(), None, MAX).await;
    assert_eq!(
        (r.base.as_str(), r.files),
        ("dev", vec!["tab.ts".to_string()])
    );
}

#[tokio::test]
async fn on_the_trunk_the_working_tree_is_reported() {
    let p = repo();
    p.write("wip.ts", "x");
    let r = changed(&p, &p.dir(), None, MAX).await;
    assert_eq!(
        (r.base.as_str(), r.files),
        ("main", vec!["wip.ts".to_string()])
    );
}

#[tokio::test]
async fn an_explicit_base_is_honoured() {
    let p = repo();
    p.git(&["checkout", "-q", "-b", "dev"]);
    p.write("line.ts", "1");
    p.commit_all("line work");
    let r = changed(&p, &p.dir(), Some("main"), MAX).await;
    assert_eq!(
        (r.base.as_str(), r.files),
        ("main", vec!["line.ts".to_string()])
    );
}

/// A project on its working line `season`, and a tab cut from it with one file
/// of its own.
struct Lines {
    p: Project,
    tab: std::path::PathBuf,
}

impl Lines {
    fn new() -> Lines {
        let p = repo();
        p.git(&["checkout", "-q", "-b", "season"]);
        p.write("line.ts", "1");
        p.commit_all("line work");
        let tab = p.base().join("tab");
        let place = tab.display().to_string();
        p.git(&["worktree", "add", "-q", "-b", "tab/x", &place]);
        let lines = Lines { p, tab };
        lines.own("tab.ts", "2");
        lines
    }

    fn own(&self, file: &str, text: &str) {
        write(&self.tab.join(file), text);
        git(&self.tab, &["add", "-A"]);
        git(&self.tab, &["commit", "-qm", "tab work"]);
    }

    /// `count` commits of the line, one file each.
    fn more(&self, name: &str, count: usize) {
        for i in 0..count {
            self.p.write(&format!("{name}{i}.ts"), "3");
            self.p.commit_all("line work");
        }
    }

    /// A remote that has the line as it is now.
    fn remote(&self, name: &str) {
        let bare = self.p.base().join(format!("{name}.git"));
        let bare = bare.display().to_string();
        self.p.git(&["init", "-q", "--bare", &bare]);
        self.p.git(&["remote", "add", name, &bare]);
        self.p.git(&["push", "-q", name, "season"]);
    }

    /// The line goes on at `remote`, and the local branch stays where it is.
    fn remote_ahead(&self, remote: &str, name: &str, count: usize) {
        self.more(name, count);
        self.p.git(&["push", "-q", remote, "season"]);
        let back = format!("HEAD~{count}");
        self.p.git(&["reset", "-q", "--hard", &back]);
    }

    /// A merge of the line that stops at a conflict.
    fn clash(&self) {
        let merge = std::process::Command::new("git")
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(["merge", "-q", "--no-commit", "season"])
            .current_dir(&self.tab)
            .output()
            .expect("git");
        assert!(!merge.status.success(), "a conflict was expected");
    }

    async fn found(&self) -> marvin_graph::impact::Branch {
        changed(&self.p, &self.tab.display().to_string(), None, MAX).await
    }

    async fn is(&self, base: &str, files: &[&str]) {
        let found = self.found().await;
        assert_eq!(
            (found.base.as_str(), &found.files[..]),
            (
                base,
                &files.iter().map(|f| f.to_string()).collect::<Vec<_>>()[..]
            )
        );
    }
}

#[tokio::test]
async fn a_line_merged_into_the_tab_is_not_the_tabs() {
    let l = Lines::new();
    l.more("later", 2);
    git(&l.tab, &["merge", "-q", "--no-edit", "season"]);
    l.is("season", &["tab.ts"]).await;
}

#[tokio::test]
async fn a_line_that_is_behind_its_remote_copy() {
    let l = Lines::new();
    l.remote("origin");
    l.remote_ahead("origin", "later", 2);
    git(&l.tab, &["merge", "-q", "--no-edit", "origin/season"]);
    l.is("origin/season", &["tab.ts"]).await;
}

#[tokio::test]
async fn a_line_that_is_far_ahead_of_its_remote_copy() {
    let l = Lines::new();
    l.remote("origin");
    l.more("later", 70);
    git(&l.tab, &["merge", "-q", "--no-edit", "season"]);
    l.is("season", &["tab.ts"]).await;
    // A tab cut from it now has nothing but its working tree.
    git(&l.tab, &["checkout", "-q", "-b", "tab/y", "season"]);
    write(&l.tab.join("new.ts"), "4");
    l.is("season", &["new.ts"]).await;
}

#[tokio::test]
async fn a_remote_with_another_name() {
    let l = Lines::new();
    l.remote("storehouse");
    l.remote_ahead("storehouse", "later", 2);
    git(&l.tab, &["merge", "-q", "--no-edit", "storehouse/season"]);
    l.is("storehouse/season", &["tab.ts"]).await;
}

#[tokio::test]
async fn of_two_remotes_the_one_the_line_follows_counts() {
    let l = Lines::new();
    l.remote("barn");
    l.remote("mill");
    l.remote_ahead("mill", "later", 2);
    git(&l.tab, &["merge", "-q", "--no-edit", "mill/season"]);
    // No upstream is set: both are asked.
    l.is("mill/season", &["tab.ts"]).await;
    l.p.git(&["branch", "-q", "--set-upstream-to=barn/season", "season"]);
    l.is("season", &["later0.ts", "later1.ts", "tab.ts"]).await;
    l.p.git(&["branch", "-q", "--set-upstream-to=mill/season", "season"]);
    l.is("mill/season", &["tab.ts"]).await;
}

#[tokio::test]
async fn a_remote_copy_that_was_rebased_does_not_count_the_line() {
    let l = Lines::new();
    l.remote("origin");
    l.p.git(&["checkout", "-q", "-b", "other", "main"]);
    l.p.write("trunk.ts", "5");
    l.p.commit_all("trunk work");
    l.p.write("line.ts", "1");
    l.p.commit_all("line work, moved");
    l.p.git(&["push", "-q", "--force", "origin", "other:season"]);
    l.p.git(&["checkout", "-q", "season"]);
    l.is("season", &["tab.ts"]).await;
}

#[tokio::test]
async fn a_pushed_tab_is_not_compared_with_its_own_copy() {
    let l = Lines::new();
    l.remote("origin");
    git(&l.tab, &["push", "-q", "-u", "origin", "tab/x"]);
    l.is("season", &["tab.ts"]).await;
}

#[tokio::test]
async fn what_an_open_merge_brings_is_not_the_tabs() {
    let l = Lines::new();
    for f in ["both.ts", "theirs.ts", "open.ts", "gone.ts"] {
        l.p.write(f, "line\n");
    }
    l.p.write("fitted.ts", "line\n");
    l.more("later", 3);
    for f in ["both.ts", "theirs.ts", "open.ts"] {
        write(&l.tab.join(f), "tab\n");
    }
    l.own("other.ts", "tab\n");
    l.clash();
    // Solved by hand, solved with the other side's text, and not solved.
    write(&l.tab.join("both.ts"), "line and tab\n");
    write(&l.tab.join("theirs.ts"), "line\n");
    git(&l.tab, &["add", "both.ts", "theirs.ts"]);
    // By hand on top of what came without a conflict.
    write(&l.tab.join("fitted.ts"), "line, fitted\n");
    std::fs::remove_file(l.tab.join("gone.ts")).expect("remove");
    let own = [
        "both.ts",
        "fitted.ts",
        "gone.ts",
        "open.ts",
        "other.ts",
        "tab.ts",
        "theirs.ts",
    ];
    l.is("season", &own).await;
    let note = l.found().await.note.expect("note");
    assert_eq!(
        note,
        "A merge is open: 3 file(s) it brought in unchanged are not listed."
    );
    // Compared with an old line, what the merge brought is left out, too.
    let old = changed(&l.p, &l.tab.display().to_string(), Some("main"), MAX).await;
    assert!(
        !old.files.iter().any(|f| f.starts_with("later")),
        "{:?}",
        old.files
    );
    git(&l.tab, &["add", "-A"]);
    git(&l.tab, &["commit", "-qm", "merged"]);
    // Nothing of the tab is left in `theirs.ts` once it is committed.
    l.is("season", &own[..6]).await;
    assert_eq!(l.found().await.note, None);
}

#[tokio::test]
async fn a_file_deleted_here_and_changed_there_is_in_conflict() {
    let l = Lines::new();
    l.p.write("line.ts", "2");
    l.p.commit_all("line work");
    std::fs::remove_file(l.tab.join("line.ts")).expect("remove");
    l.own("other.ts", "tab\n");
    l.clash();
    l.is("season", &["line.ts", "other.ts", "tab.ts"]).await;
}

#[tokio::test]
async fn an_open_merge_of_several_branches() {
    let l = Lines::new();
    for side in ["hops", "malt"] {
        l.p.git(&["checkout", "-q", "-b", side, "season"]);
        l.p.write(&format!("{side}.ts"), "1");
        l.p.commit_all("side work");
    }
    l.p.git(&["checkout", "-q", "season"]);
    git(&l.tab, &["merge", "-q", "--no-commit", "hops", "malt"]);
    l.is("season", &["tab.ts"]).await;
    write(&l.tab.join("malt.ts"), "2");
    l.is("season", &["malt.ts", "tab.ts"]).await;
}

/// The heading gave the number that was analysed as if it were the whole.
#[tokio::test]
async fn a_branch_over_the_limit_gives_its_real_number() {
    let p = repo();
    p.write("src/late.ts", "//\n");
    let late = p.path("src/late.ts");
    p.graph(&json!({"nodes": [member("late", "late()", &late, 1, "Late"), member("user", "user()", &late, 1, "Late")],
        "links": [calls("user", "late", &late, "L1")]}));
    for i in 0..MAX + 6 {
        p.write(&format!("many/f{i}.txt"), "");
    }
    let said = call_in(
        &p.engine(),
        &p.dir(),
        &p.dir(),
        "graph_change_impact",
        json!({}),
    )
    .await;
    for want in [
        "Partial: this branch changes 5007 files; only the first 5000 of 5007",
        "Branch vs main: 5000 of 5007 file(s)",
    ] {
        assert!(said.text.contains(want), "{want}: {}", said.text);
    }
}

fn big() -> Project {
    let mut p = project();
    p.set("MARVIN_GRAPH_INPROC_MAX_MB", "8");
    for f in ["billing.ts", "api.ts", "jobs.ts"] {
        p.write(&format!("src/{f}"), "//\n");
    }
    let f = |n: &str| p.path(&format!("src/{n}"));
    let mut nodes = vec![
        member("billing", "billing.ts", &f("billing.ts"), 1, "Billing"),
        member("charge", "charge()", &f("billing.ts"), 1, "Billing"),
        member("route", "POST()", &f("api.ts"), 2, "HTTP routes"),
        member("nightly", "nightly()", &f("jobs.ts"), 3, "Jobs"),
    ];
    let pad = "x".repeat(2000);
    for i in 0..5000 {
        nodes.push(json!({"id": format!("pad{i}"), "label": format!("pad{i}()"), "file_type": "code", "source_file": f("jobs.ts"), "blob": pad}));
    }
    let links = [
        calls("route", "charge", &f("api.ts"), "L12"),
        calls("nightly", "charge", &f("jobs.ts"), "L40"),
    ];
    p.graph(&json!({"directed": false, "nodes": nodes, "links": links}));
    p
}

async fn traced(graph: &Arc<Graph>, p: &Project) -> Said {
    call_in(
        graph,
        &p.dir(),
        &p.dir(),
        "graph_change_impact",
        json!({"files": ["src/billing.ts"]}),
    )
    .await
}

#[tokio::test]
async fn an_oversized_graph_is_sliced_in_a_subprocess() {
    let p = big();
    let res = traced(&p.engine(), &p).await;
    assert!(!res.is_error, "{}", res.text);
    assert!(!res.text.contains("too large"));
    for want in [
        "1 code symbol(s), 2 external caller(s)",
        "charge:",
        "src/api.ts:L12",
        "Billing",
    ] {
        assert!(res.text.contains(want), "{want}: {}", res.text);
    }
}

fn sliced(p: &Project, free: f64, wait_ms: u64) -> Arc<Graph> {
    let deps = marvin_graph::gate::Deps {
        free_pct: Arc::new(move || Box::pin(async move { Some(free) })),
        ..Default::default()
    };
    let home = p.base().join("home").display().to_string();
    let mut graph = Graph::with_deps(p.env(), home, p.dir(), deps);
    graph.slice_wait = std::time::Duration::from_millis(wait_ms);
    Arc::new(graph)
}

#[tokio::test]
async fn the_slicer_refuses_when_memory_is_short() {
    let mut p = big();
    p.set("MARVIN_GRAPH_REFRESH_MIN_FREE_PCT", "30");
    let res = traced(&sliced(&p, 12.0, 1000), &p).await;
    assert!(res.is_error);
    assert!(
        res.text
            .contains("available memory is 12 %, below the 30 % floor"),
        "{}",
        res.text
    );
}

/// The original's gate is configured to one slot; the port has two, so three
/// calls find it full.
#[tokio::test]
async fn a_slice_that_waits_too_long_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let mut p = big();
    // The slicer holds its slot until the refused call lets it go, so a busy
    // machine cannot free one before the third call asks.
    let go = p.base().join("go");
    let python = p.base().join("held-python");
    let script = format!(
        "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.02; done\nexec python3 \"$@\"\n",
        go.display()
    );
    std::fs::write(&python, script).expect("stand-in");
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).expect("mode");
    p.set("MARVIN_SLICE_PYTHON", &python.display().to_string());
    let graph = sliced(&p, 90.0, 1);
    let call = || async {
        let res = traced(&graph, &p).await;
        if res.is_error {
            std::fs::write(&go, "").expect("release");
        }
        res
    };
    let (a, b, c) = tokio::join!(call(), call(), call());
    let all = [a, b, c];
    assert_eq!(all.iter().filter(|r| !r.is_error).count(), 2);
    let refused = all.iter().find(|r| r.is_error).expect("one refused");
    assert!(
        refused.text.contains("slices are already running"),
        "{}",
        refused.text
    );
}

#[tokio::test]
async fn a_slice_queues_when_a_slot_frees_in_time() {
    let p = big();
    let graph = sliced(&p, 90.0, 30_000);
    let (a, b, c) = tokio::join!(traced(&graph, &p), traced(&graph, &p), traced(&graph, &p));
    assert!(!a.is_error && !b.is_error && !c.is_error);
}
