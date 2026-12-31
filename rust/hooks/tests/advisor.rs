//! `advisor-verdict.test.ts` and `numbered-file-collision.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::{Value, json};

const REPLY: &str = include_str!("fixtures/advisor-reply-go-with-caveats.md");

#[test]
fn a_real_reply() {
    let parsed = parse_advisor_reply(REPLY);
    assert_eq!(parsed.verdict, Verdict::GoWithCaveats);
    assert!(!parsed.structured);
    assert_eq!(parsed.caveats.len(), 4);
    for (caveat, word) in
        parsed
            .caveats
            .iter()
            .zip(["quantify", "tripwire", "spot-check", "amend ADR-0901"])
    {
        assert!(caveat.contains(word), "{caveat}");
    }
    let broken = format!("{REPLY}\n\n```marvin-verdict\nnothing parseable here\n```");
    let parsed = parse_advisor_reply(&broken);
    assert_eq!(
        (parsed.verdict, parsed.structured),
        (Verdict::GoWithCaveats, false)
    );
}

#[test]
fn verdict_sections_and_words() {
    let echoed = "You asked me to end on ## Verdict (go|go-with-caveats|reject).\n\n## Verdict\n\n**Reject.** The migration drops a column.";
    assert_eq!(
        classify_verdict(&extract_verdict_section(echoed)),
        Verdict::Reject
    );
    let section =
        extract_verdict_section("## Verdict\n\n**Go.** Looks right.\n\n## Appendix\n\nNotes here.");
    assert!(section.contains("Looks right") && !section.contains("Notes here"));
    for (text, want) in [
        ("**Go-with-caveats.** Ship it, but…", Verdict::GoWithCaveats),
        ("Go with caveats — see below", Verdict::GoWithCaveats),
        ("**Reject.** Do not let this go to prod.", Verdict::Reject),
        ("", Verdict::Unparsed),
        ("**Go.** No concerns.", Verdict::Go),
    ] {
        assert_eq!(classify_verdict(text), want, "{text}");
    }
    assert_eq!(
        parse_advisor_reply("Some prose with no heading.").verdict,
        Verdict::Unparsed
    );
}

#[test]
fn caveats_and_titles() {
    let listed = extract_caveats(
        "**Go-with-caveats.**\n\n1. Add a rollback path.\n2. Pin the schema version.",
    );
    assert_eq!(listed, ["Add a rollback path.", "Pin the schema version."]);
    let inline = extract_caveats("Go-with-caveats. But: (1) add a test, and (2) amend the ADR.");
    assert_eq!(inline.len(), 2);
    assert!(inline[1].contains("amend the ADR"));
    let title = caveat_title(
        "quantify and document the ~1-day delivery gap (this is the compliance-relevant part, not the 500)",
    );
    assert!(
        title.chars().count() <= 91 && title.contains("quantify"),
        "{title}"
    );
}

#[test]
fn result_shapes() {
    for (response, want) in [
        (json!("plain"), "plain"),
        (json!({"content": "string content"}), "string content"),
        (
            json!({"content": [{"type": "text", "text": "block"}]}),
            "block",
        ),
        (json!({"text": "bare text"}), "bare text"),
        (Value::Null, ""),
    ] {
        assert_eq!(tool_response_text(&response), want);
    }
}

#[test]
fn the_structured_block() {
    let reply = "## Verdict\n\n**Go-with-caveats.** Ship it.\n\n```marvin-verdict\nverdict: go-with-caveats\ncaveats:\n- Quantify the delivery gap\n- Add a deploy-time tripwire\n```";
    let parsed = parse_advisor_reply(reply);
    assert!(parsed.structured);
    assert_eq!(parsed.verdict, Verdict::GoWithCaveats);
    assert_eq!(
        parsed.caveats,
        ["Quantify the delivery gap", "Add a deploy-time tripwire"]
    );
    let block =
        |body: &str| parse_verdict_block(&format!("```marvin-verdict\n{body}\n```")).unwrap();
    assert_eq!(
        block("verdict: reject\ncaveats:\n- first caveat that\n  wraps onto a second line").caveats,
        ["first caveat that wraps onto a second line"]
    );
    let sloppy =
        block("verdict: **Reject**.\ncaveats:\n* first, with a star bullet\n1. second, numbered");
    assert_eq!(sloppy.verdict, Verdict::Reject);
    assert_eq!(
        sloppy.caveats,
        ["first, with a star bullet", "second, numbered"]
    );
    assert_eq!(
        block("verdict: go with caveats").verdict,
        Verdict::GoWithCaveats
    );
}

fn event(reply: &str, input: Value) -> Value {
    json!({"hook_event_name": "PostToolUse", "tool_name": "Agent", "tool_input": input,
        "tool_response": {"content": [{"type": "text", "text": reply}]}})
}

fn asked(reply: &str) -> Value {
    event(
        reply,
        json!({"subagent_type": "advisor", "description": "advisor: the migration"}),
    )
}

fn context(said: &Said) -> &str {
    said.context.as_deref().unwrap_or_default()
}

fn record(p: &Project) -> String {
    std::fs::read_to_string(p.root.join(".marvin/advisor-caveats.md")).unwrap_or_default()
}

async fn answered(ctx: &mut DesignCtx, event: Value) -> Said {
    said(post_tool_use(ctx, &event).await)
}

#[tokio::test]
async fn which_dispatches_are_the_advisor() {
    let p = Project::new();
    for (tool, kind, description, yes) in [
        ("Agent", "advisor", "review it", true),
        ("Agent", "general-purpose", "advisor: review", true),
        ("Agent", "scout", "scout: find ids", false),
        ("Bash", "advisor", "", false),
    ] {
        let mut ctx = p.ctx();
        let mut e = event(
            REPLY,
            json!({"subagent_type": kind, "description": description}),
        );
        e["tool_name"] = tool.into();
        let said = answered(&mut ctx, e).await;
        assert_eq!(said.context.is_some(), yes, "{tool} {kind}");
        assert_eq!(ctx.advisor_verdict.is_some(), yes);
    }
}

#[tokio::test]
async fn caveats_are_recorded_and_add_up() {
    let p = Project::new();
    let mut ctx = p.ctx();
    answered(&mut ctx, asked(REPLY)).await;
    let text = record(&p);
    assert!(text.contains("advisor caveats on"));
    assert_eq!(text.lines().filter(|l| l.starts_with("- **")).count(), 4);
    assert_eq!(ctx.advisor_verdict.as_deref(), Some("go-with-caveats"));
    answered(&mut ctx, asked(REPLY)).await;
    assert_eq!(ctx.advisor_conditions.as_ref().unwrap().len(), 8);
    assert!(!p.root.join(".marvin/backlog").exists());
}

#[tokio::test]
async fn reject_go_unparsed_and_no_caveat() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let reject = asked("## Verdict\n\n**Reject.** The guard is per-table.");
    let said = answered(&mut ctx, reject).await;
    assert_eq!(ctx.advisor_verdict.as_deref(), Some("reject"));
    assert!(context(&said).contains("rejected") && context(&said).contains("blocked once"));
    let loose = asked("## Verdict\n\n**Go-with-caveats.** Be careful about the rollout window.");
    answered(&mut ctx, loose).await;
    assert!(record(&p).contains("rollout window"));
    let mut ctx = p.ctx();
    answered(&mut ctx, asked("## Verdict\n\n**Go.** No concerns.")).await;
    assert_eq!(
        (ctx.advisor_verdict.as_deref(), &ctx.advisor_conditions),
        (Some("go"), &None)
    );
    let mut ctx = p.ctx();
    let said = answered(&mut ctx, asked("Just some prose.")).await;
    assert_eq!(said.output, json!({}));
    assert_eq!(ctx.advisor_verdict.as_deref(), Some("unparsed"));
    let huge = "x".repeat(20_000);
    answered(
        &mut ctx,
        asked(&format!("## Verdict\n\n**Go-with-caveats.** {huge}")),
    )
    .await;
    assert!(record(&p).len() > 20_000);
}

#[tokio::test]
async fn a_record_that_cannot_be_written_is_said() {
    let p = Project::new();
    std::fs::create_dir_all(p.root.join(".marvin/advisor-caveats.md")).unwrap();
    let mut ctx = p.ctx();
    let said = answered(&mut ctx, asked(REPLY)).await;
    assert!(
        context(&said).contains("could NOT be written"),
        "{}",
        context(&said)
    );
    assert!(context(&said).contains("ONLY in this context window"));
    assert!(ctx.advisor_conditions.is_some());
    let failures = ["quantify the gap: backlog already has 200 open items".to_string()];
    let line = advisor_context_line(Verdict::GoWithCaveats, 3, false, &failures);
    assert!(line.contains("200 open items") && line.contains("ONLY in this context window"));
    let line = advisor_context_line(Verdict::GoWithCaveats, 2, true, &["x: cap reached".into()]);
    assert!(
        line.contains(".marvin/advisor-caveats.md") && line.contains("outside the review flow")
    );
}

#[test]
fn which_names_carry_a_number() {
    for (path, token) in [
        ("docs/adr/0491-errors.md", Some("0491")),
        (
            "db/migration/V202610021010__retry.sql",
            Some("V202610021010"),
        ),
        ("db/migrate/0042_add_users.py", Some("0042")),
        ("db/migration/V12__add_users.sql", Some("V12")),
        ("migrations/v2.1.3__x.sql", None),
        ("docs/handoff/2026-10-02-h10a.md", None),
        ("README.md", None),
        ("src/12.ts", None),
    ] {
        assert_eq!(sequence_token(path).as_deref(), token, "{path}");
    }
}

#[test]
fn collisions() {
    let at = |path: &str, place: &str| Numbered {
        path: path.into(),
        place: place.into(),
    };
    let of = |mine: &str, others: &[Numbered]| find_collisions(&[mine.to_string()], others);
    let c = of(
        "docs/adr/0495-export-pack.md",
        &[
            at("docs/adr/0495-mail-sender.md", "/wt/h6"),
            at("docs/adr/0497-parity.md", "/wt/h7b"),
        ],
    );
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].theirs.path, "docs/adr/0495-mail-sender.md");
    assert_eq!(c[0].suggestion, "0498");
    let c = of(
        "db/V202610021010__a.sql",
        &[at("db/V202610021010__b.sql", "HEAD")],
    );
    assert_eq!(c[0].suggestion, "V202610021011");
    for (mine, theirs) in [
        ("docs/adr/0491-x.md", "docs/adr/0491-x.md"),
        ("a/0491-x.md", "b/0491-y.md"),
        ("h/2026-10-02-a.md", "h/2026-10-02-b.md"),
    ] {
        assert!(of(mine, &[at(theirs, "/wt")]).is_empty(), "{mine}");
    }
}

/// A project and two sibling worktrees, `a` (the tab) and `b`.
fn siblings(first: &[(&str, &str)]) -> (Project, String, String) {
    let p = Project::new();
    p.repo();
    p.git(&["config", "core.quotePath", "true"]);
    for (path, text) in first {
        p.write(path, text);
    }
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "first", "--allow-empty"]);
    let (a, b) = (
        p.path(".marvin/worktrees/tab-a"),
        p.path(".marvin/worktrees/tab-b"),
    );
    p.git(&["worktree", "add", "-q", "-b", "a", &a]);
    p.git(&["worktree", "add", "-q", "-b", "b", &b]);
    // Only the numbers are looked at here.
    let off = marvin_practice::sets::Change {
        on: Some(false),
        ..Default::default()
    };
    let project = marvin_base::projects::slugify_work_dir(&p.cwd());
    for id in ["builtin:ship-review", "builtin:ship-impact"] {
        p.rules.change(&project, id, &off).unwrap().unwrap();
    }
    (p, a, b)
}

/// The refusal for committing `mine` in the tab.
async fn commit_in(p: &Project, tab: &str, mine: &str) -> Option<String> {
    let tree = std::path::Path::new(tab);
    write(&tree.join(mine), "mine\n");
    git(tree, &["add", "-A"]);
    let mut ctx = DesignCtx::new(TurnSetup {
        session_cwd: tab.into(),
        ..p.setup()
    });
    p.bash(&mut ctx, "git commit -m x").await.deny
}

#[tokio::test]
async fn a_sibling_tree_holds_the_number() {
    let (p, a, b) = siblings(&[("docs/adr/0001-first.md", "x")]);
    let b_dir = std::path::Path::new(&b);
    write(&b_dir.join("docs/adr/0002-from-b.md"), "y");
    git(b_dir, &["add", "."]);
    git(b_dir, &["commit", "-qm", "b"]);
    write(&b_dir.join("docs/adr/0003-pending.md"), "z");
    let deny = commit_in(&p, &a, "docs/adr/0002-from-a.md").await.unwrap();
    assert!(
        deny.contains("0004") && deny.contains("0002-from-b.md"),
        "{deny}"
    );
}

#[tokio::test]
async fn names_git_would_quote_and_renumberings() {
    let (p, a, b) = siblings(&[
        ("docs/adr/0001-né \"a\".md", "one\n"),
        (
            "docs/adr/0002-second.md",
            "the second decision, long enough to be a rename\n",
        ),
    ]);
    let b_dir = std::path::Path::new(&b);
    write(&b_dir.join("docs/adr/0005-né \"b\".md"), "y");
    git(b_dir, &["add", "."]);
    git(b_dir, &["commit", "-qm", "b"]);
    write(&b_dir.join("docs/adr/0006-șt 'p'.md"), "z");
    git(
        b_dir,
        &["mv", "docs/adr/0002-second.md", "docs/adr/0004-second.md"],
    );
    for (mine, theirs) in [
        ("docs/adr/0005-mine.md", "0005-né \"b\".md"),
        ("docs/adr/0006-mine.md", "0006-șt 'p'.md"),
        ("docs/adr/0004-mine.md", "0004-second.md"),
        ("docs/adr/0001-mine.md", "0001-né \"a\".md"),
    ] {
        let tree = std::path::Path::new(&a);
        git(tree, &["reset", "-q", "--hard", "HEAD"]);
        git(tree, &["clean", "-qfd"]);
        let deny = commit_in(&p, &a, mine).await.unwrap();
        assert!(deny.contains(theirs) && deny.contains("0007"), "{deny}");
    }
}

#[tokio::test]
async fn the_collision_refuses_twice() {
    let (p, a, b) = siblings(&[]);
    write(
        &std::path::Path::new(&b).join("docs/adr/0495-theirs.md"),
        "y",
    );
    write(&std::path::Path::new(&a).join("docs/adr/0495-mine.md"), "x");
    git(std::path::Path::new(&a), &["add", "-A"]);
    let mut ctx = DesignCtx::new(TurnSetup {
        session_cwd: a.clone(),
        ..p.setup()
    });
    for _ in 0..2 {
        let deny = p.bash(&mut ctx, "git commit -m x").await.deny.unwrap();
        assert!(deny.contains("0496"), "{deny}");
    }
    assert_eq!(p.bash(&mut ctx, "git commit -m x").await.deny, None);
    assert_eq!(p.bash(&mut ctx, "git status").await.deny, None);
    let mut free = p.ctx();
    assert_eq!(p.bash(&mut free, "git commit -m x").await.deny, None);
}

/// Commits files on a branch.
fn commit_all(tree: &str, files: &[&str]) {
    let tree = std::path::Path::new(tree);
    for f in files {
        write(&tree.join(f), f);
    }
    git(tree, &[&["add", "--"], files].concat());
    git(tree, &["commit", "-qm", "files"]);
}

/// What the tab `a` is told when it commits `mine` beside what is `there`.
async fn beside(there: &[&str], mine: &[&str]) -> Option<String> {
    let there: Vec<(&str, &str)> = there.iter().map(|f| (*f, *f)).collect();
    let (p, a, _) = siblings(&there);
    for f in mine {
        write(&std::path::Path::new(&a).join(f), f);
    }
    commit_staged(&p, &a).await
}

/// Stages all there is and asks for the commit.
async fn commit_staged(p: &Project, tab: &str) -> Option<String> {
    git(std::path::Path::new(tab), &["add", "-A"]);
    let mut ctx = DesignCtx::new(TurnSetup {
        session_cwd: tab.into(),
        ..p.setup()
    });
    p.bash(&mut ctx, "git commit -m x").await.deny
}

#[tokio::test]
async fn a_picture_a_video_and_a_pdf_carry_no_number() {
    for name in [
        "shots/x112-390-before.png",
        "shots/0491-before.JPG",
        "shots/0491-tour.mp4",
        "shots/0491-report.pdf",
    ] {
        assert_eq!(sequence_token(name), None, "{name}");
    }
    let there = [
        "shots/x112-390-before.png",
        "shots/x113-menu.png",
        "shots/x114-list.png",
        "shots/x115-form.png",
        "shots/x116-page.png",
    ];
    let mine = ["shots/x112-390-after.png", "shots/x112-wide-after.png"];
    assert_eq!(beside(&there, &mine).await, None);
}

/// The number is a topic there: one number, or most of them under more names.
#[tokio::test]
async fn a_number_that_is_a_topic_is_no_series() {
    let mine = ["notes/X112-390-AFTER.txt", "notes/X112-WIDE-AFTER.txt"];
    assert_eq!(beside(&["notes/X112-390-BEFORE.txt"], &mine).await, None);
    let there = [
        "notes/X112-390-BEFORE.txt",
        "notes/X113-390-BEFORE.txt",
        "notes/X113-390-AFTER.txt",
        "notes/X114-390-BEFORE.txt",
        "notes/X114-390-AFTER.txt",
        "notes/X115-MENU.txt",
    ];
    assert_eq!(beside(&there, &mine).await, None);
}

#[tokio::test]
async fn a_padded_number_or_a_migration_is_a_series_in_any_folder() {
    for (there, mine, next) in [
        ("adr/0491-cache.md", "adr/0491-queue.md", "0492"),
        ("adr/D007-cache.md", "adr/D007-queue.md", "D008"),
        ("db/V12__users.sql", "db/V12__orders.sql", "V13"),
        (
            "db/V20260102__users.sql",
            "db/V20260102__orders.sql",
            "V20260103",
        ),
    ] {
        let deny = beside(&[there], &[mine]).await.unwrap();
        let line = format!("`{mine}` uses the same number as `{there}`");
        assert!(deny.contains(&line) && deny.contains(next), "{deny}");
    }
}

#[tokio::test]
async fn other_numbers_count_where_the_folder_shows_a_series() {
    let there = ["log/101-a.md", "log/102-b.md"];
    let deny = beside(&there, &["log/102-c.md"]).await;
    assert_eq!(deny, None, "two numbers are no series");
    let there = ["log/101-a.md", "log/102-b.md", "log/103-c.md"];
    let deny = beside(&there, &["log/103-d.md"]).await.unwrap();
    assert!(deny.contains("next free: `104`"), "{deny}");
    // Another letter is another series.
    assert_eq!(beside(&there, &["log/R103-d.md"]).await, None);
}

#[tokio::test]
async fn one_old_duplicate_does_not_end_a_series() {
    let there = [
        "log/101-a.md",
        "log/102-b.md",
        "log/102-old.md",
        "log/103-c.md",
        "log/104-d.md",
        "log/105-e.md",
    ];
    let deny = beside(&there, &["log/105-mine.md"]).await.unwrap();
    assert!(
        deny.contains("105-e.md") && deny.contains("next free: `106`"),
        "{deny}"
    );
    assert_eq!(beside(&there, &["log/106-mine.md"]).await, None);
    let padded = ["adr/0001-a.md", "adr/0001-old.md", "adr/0002-b.md"];
    assert!(beside(&padded, &["adr/0002-mine.md"]).await.is_some());
}

/// The two halves of one migration share their number.
#[tokio::test]
async fn up_and_down_are_one_name() {
    let there = [
        "db/201_users.up.sql",
        "db/201_users.down.sql",
        "db/202_orders.up.sql",
        "db/202_orders.down.sql",
        "db/203_items.up.sql",
    ];
    assert_eq!(beside(&there, &["db/203_items.down.sql"]).await, None);
    let deny = beside(&there, &["db/203_other.up.sql"]).await.unwrap();
    assert!(deny.contains("next free: `204`"), "{deny}");
    let there = ["db/0042_users.up.sql"];
    assert_eq!(beside(&there, &["db/0042_users.down.sql"]).await, None);
}

/// A file that gets another name frees the one it had.
#[tokio::test]
async fn a_renamed_file_does_not_clash_with_itself() {
    let (p, a, _) = siblings(&[("adr/0001-cache.md", "the cache decision\n")]);
    let tree = std::path::Path::new(&a);
    git(
        tree,
        &["mv", "adr/0001-cache.md", "adr/0001-cache-of-pages.md"],
    );
    assert_eq!(commit_staged(&p, &a).await, None);
}

/// Merging the main branch into the tab brings its file: the tab's own is the
/// one to renumber, and once it is, the merge goes through.
#[tokio::test]
async fn a_merge_that_brings_the_number_names_the_tabs_own_file() {
    let (p, a, b) = siblings(&[("adr/0001-first.md", "x")]);
    commit_all(&a, &["adr/0002-mine.md"]);
    commit_all(&p.path(""), &["adr/0002-theirs.md", "adr/0003-more.md"]);
    // Not this tab's to renumber: another tab's file has a number of the main
    // branch too.
    write(&std::path::Path::new(&b).join("adr/0003-pending.md"), "y");
    let tree = std::path::Path::new(&a);
    git(tree, &["merge", "-q", "--no-ff", "--no-commit", "main"]);
    let deny = commit_staged(&p, &a).await.unwrap();
    let line = "`adr/0002-mine.md` uses the same number as `adr/0002-theirs.md` \
                (in the branch being merged) — next free: `0004`";
    assert!(deny.contains(line), "{deny}");
    assert_eq!(deny.matches("uses the same number").count(), 1, "{deny}");
    git(tree, &["mv", "adr/0002-mine.md", "adr/0004-mine.md"]);
    assert_eq!(commit_staged(&p, &a).await, None);
}

/// What the main branch has twice already is not for the tab to put right.
#[tokio::test]
async fn a_merge_that_brings_an_old_duplicate_passes() {
    let (p, a, _) = siblings(&[("adr/0001-first.md", "x")]);
    commit_all(&a, &["adr/0005-mine.md"]);
    commit_all(&p.path(""), &["adr/0001-again.md"]);
    let tree = std::path::Path::new(&a);
    git(tree, &["merge", "-q", "--no-ff", "--no-commit", "main"]);
    assert_eq!(commit_staged(&p, &a).await, None);
}

/// A file the tab writes while it merges is its own.
#[tokio::test]
async fn a_file_added_in_the_merge_itself_is_the_tabs() {
    let (p, a, _) = siblings(&[("adr/0001-first.md", "x")]);
    commit_all(&a, &["other.txt"]);
    commit_all(&p.path(""), &["adr/0002-theirs.md"]);
    let tree = std::path::Path::new(&a);
    git(tree, &["merge", "-q", "--no-ff", "--no-commit", "main"]);
    let deny = commit_in(&p, &a, "adr/0002-mine.md").await.unwrap();
    assert!(
        deny.contains("`adr/0002-mine.md` uses the same number as `adr/0002-theirs.md`"),
        "{deny}"
    );
}
