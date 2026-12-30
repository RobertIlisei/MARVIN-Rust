//! ADR-0158: a rule that is off neither refuses nor reminds, what protects the
//! work is there in every choice, and the template is how MARVIN works until somebody
//! chooses.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::projects::slugify_work_dir;
use marvin_hooks::*;
use marvin_practice::sets::{Change, Set, Start};
use serde_json::{Value, json};

const MET: &str =
    "**Scope met:** done. Anything else, or should I stop?\n<!-- marvin:scope-met -->";

fn choose(p: &Project, set: Set, from: Option<Start>) {
    let id = slugify_work_dir(&p.cwd());
    let to = p.rules.target(Some(&id), set, from);
    p.rules.choose(&id, to).unwrap();
}

fn change(p: &Project, id: &str, change: Change) {
    let project = slugify_work_dir(&p.cwd());
    p.rules.change(&project, id, &change).unwrap().unwrap();
}

/// A repository with a graph, code, and a change on a sign-in path.
fn project() -> Project {
    let p = Project::new();
    p.repo();
    p.graph();
    for i in 0..30 {
        p.write(&format!("src/f{i}.ts"), &"line\n".repeat(300));
    }
    p.write("src/auth/login.ts", "export const a = 1;\n");
    p.git(&["add", "src/auth"]);
    p
}

fn close(ctx: &mut DesignCtx, text: &str, edits: u32) -> PreAnswer {
    let turn = TurnFacts {
        mutations: edits,
        mode: "agent".into(),
        plan_open_steps: vec!["[2] later".into()],
        ..TurnFacts::default()
    };
    let facts = CloseFacts {
        last_message: text,
        stop_hook_active: false,
        turn,
        backlog: None,
        skills: None,
    };
    turn_close(ctx, &facts)
}

fn failed() -> Value {
    json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
        "tool_input": {"command": "npm test"}})
}

/// One long turn that breaks every rule the hooks know. What each call was
/// answered, without the folder it ran in.
async fn trace(p: &Project) -> Vec<String> {
    let mut ctx = p.ctx();
    let mut out = Vec::new();
    for i in 0..30 {
        out.push(p.read(&mut ctx, &format!("src/f{i}.ts")).await.output);
    }
    for _ in 0..3 {
        out.push(p.edit(&mut ctx, "src/auth/login.ts").await.output);
    }
    tool_failed(&mut ctx, &failed());
    out.push(p.bash(&mut ctx, "npm test").await.output);
    for _ in 0..4 {
        out.push(p.bash(&mut ctx, "git commit -m x").await.output);
    }
    out.push(close(&mut ctx, "All files are changed.", 3).output);
    out.iter()
        .map(|v| v.to_string().replace(&p.cwd(), "<project>"))
        .collect()
}

fn silent(answers: &[String]) -> bool {
    answers.iter().all(|a| a == "{}")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_template_refuses_and_reminds_as_before() {
    let before = trace(&project()).await;
    assert!(!silent(&before));
    for (set, from) in [(Set::Template, None), (Set::Own, Some(Start::Template))] {
        let p = project();
        choose(&p, set, from);
        assert_eq!(trace(&p).await, before);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn blank_neither_refuses_nor_reminds() {
    let p = project();
    choose(&p, Set::Blank, None);
    let answers = trace(&p).await;
    assert!(silent(&answers), "{answers:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn blank_still_holds_what_protects_the_work() {
    let p = project();
    choose(&p, Set::Blank, None);
    let mut ctx = p.ctx();
    // A search that would wait for input for ever.
    let said = p.bash(&mut ctx, "rg pattern && git status").await;
    assert!(said.deny.unwrap().contains("stdin"));
    // A number another worktree holds.
    p.git(&["branch", "other"]);
    let sibling = p.root.with_file_name("sibling");
    p.git(&["worktree", "add", "-q", sibling.to_str().unwrap(), "other"]);
    write(&sibling.join("docs/decisions/0007-theirs.md"), "# theirs\n");
    git(&sibling, &["add", "-A"]);
    git(&sibling, &["commit", "-qm", "theirs"]);
    p.write("docs/decisions/0007-ours.md", "# ours\n");
    p.git(&["add", "docs"]);
    let said = p.bash(&mut ctx, "git commit -m x").await;
    assert!(said.deny.unwrap().contains("0007-theirs.md"));
}

#[tokio::test(flavor = "multi_thread")]
async fn each_rule_alone_is_silent_when_off() {
    // The rule, and what only it says.
    for (id, words) in [
        ("builtin:graphify-first", "graphify-first"),
        ("builtin:advisor-on-adr", "advisor-on-ADR-trigger"),
        ("builtin:command-retry", "command retry"),
        ("builtin:ship-review", "ship-review gate"),
        ("builtin:ship-impact", "graph_change_impact"),
        ("builtin:scope-met", "Scope met"),
    ] {
        let p = project();
        choose(&p, Set::Own, Some(Start::Template));
        let said = |all: Vec<String>| all.iter().any(|a| a.contains(words));
        assert!(said(trace(&p).await), "{id} says nothing while it is on");
        change(
            &p,
            id,
            Change {
                on: Some(false),
                ..Change::default()
            },
        );
        assert!(!said(trace(&p).await), "{id} still speaks");
    }
}

fn unreviewed(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .find_map(|e| match e {
            Effect::Unreviewed(skills) => {
                let mut skills = skills.clone();
                skills.sort();
                Some(skills)
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// Without the review rule the commit passes, and what it lacked is on record.
#[tokio::test(flavor = "multi_thread")]
async fn a_commit_without_its_review_is_on_record() {
    let commit = json!({"command": "git commit -m x"});
    let p = project();
    choose(&p, Set::Blank, None);
    let said = p.pre(&mut p.ctx(), "Bash", commit.clone()).await;
    assert_eq!(said.deny, None);
    assert_eq!(unreviewed(&said.effects), ["pr-review", "security-audit"]);

    let p = project();
    choose(&p, Set::Blank, None);
    let mut ctx = p.ctx();
    for skill in ["pr-review", "security-audit"] {
        p.skill(&mut ctx, skill, true).await;
    }
    let said = p.pre(&mut ctx, "Bash", commit.clone()).await;
    assert!(unreviewed(&said.effects).is_empty());

    // With the rule on it is refused, so there is nothing to record.
    let p = project();
    let said = p.pre(&mut p.ctx(), "Bash", commit).await;
    assert!(said.deny.is_some() && unreviewed(&said.effects).is_empty());
}

/// The review rule alone, so that nothing else stops the commit.
fn only_review(p: &Project) {
    choose(p, Set::Own, Some(Start::Blank));
    let on = Change {
        on: Some(true),
        ..Change::default()
    };
    change(p, "builtin:ship-review", on);
}

/// A stop can give way too, and what passes then was not reviewed either.
#[tokio::test(flavor = "multi_thread")]
async fn a_commit_that_a_stopping_rule_let_through_is_on_record() {
    let commit = json!({"command": "git commit -m x"});
    let third = async |p: &Project| {
        let mut ctx = p.ctx();
        for _ in 0..2 {
            let said = p.pre(&mut ctx, "Bash", commit.clone()).await;
            assert!(said.deny.is_some() && unreviewed(&said.effects).is_empty());
        }
        let said = p.pre(&mut ctx, "Bash", commit.clone()).await;
        assert_eq!(said.deny, None);
        unreviewed(&said.effects)
    };

    let twice = Change {
        brake: Some("twice"),
        ..Change::default()
    };
    // The user chose "stop twice": a large change away from every boundary.
    let p = project();
    only_review(&p);
    change(&p, "builtin:ship-review", twice);
    p.git(&["reset", "-q"]);
    p.write("src/large.ts", &"line\n".repeat(80));
    p.git(&["add", "src/large.ts"]);
    assert_eq!(third(&p).await, ["pr-review"]);

    // A sign-in path too.
    let p = project();
    only_review(&p);
    change(&p, "builtin:ship-review", twice);
    assert_eq!(third(&p).await, ["pr-review", "security-audit"]);

    // Gates that are only measured refuse nothing.
    let p = project();
    only_review(&p);
    let mut measured = DesignCtx::new(TurnSetup {
        mode: Mode::Measure,
        ..p.setup()
    });
    let said = p.pre(&mut measured, "Bash", commit.clone()).await;
    assert_eq!(said.deny, None);
    assert_eq!(unreviewed(&said.effects), ["pr-review", "security-audit"]);

    // Reviewed: nothing is on record.
    let p = project();
    only_review(&p);
    let mut ctx = p.ctx();
    for skill in ["pr-review", "security-audit"] {
        p.skill(&mut ctx, skill, true).await;
    }
    let said = p.pre(&mut ctx, "Bash", commit).await;
    assert!(said.deny.is_none() && unreviewed(&said.effects).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hand_off_is_asked_for_by_its_own_rule() {
    let p = project();
    choose(&p, Set::Own, Some(Start::Blank));
    assert_eq!(close(&mut p.ctx(), "Done.", 3).output, json!({}));
    let on = Change {
        on: Some(true),
        ..Change::default()
    };
    change(&p, "builtin:scope-met", on);
    assert_eq!(close(&mut p.ctx(), "Done.", 3).output["decision"], "block");
    assert_eq!(close(&mut p.ctx(), MET, 3).output, json!({}));
    // The stale list is the other rule's.
    change(&p, "builtin:plan-upkeep", on);
    assert_eq!(close(&mut p.ctx(), MET, 3).output["decision"], "block");
}
