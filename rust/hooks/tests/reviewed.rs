//! ADR-0104, ADR-0158: a review counts when it ran, and commits are judged by
//! what is in them, whatever made them.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::projects::slugify_work_dir;
use marvin_hooks::*;
use marvin_practice::sets::{Set, Start};
use serde_json::{Value, json};

const CI: &str = ".github/workflows/deploy.yml";
const COMMIT: &str = "git add -A && git commit -qm x";

/// A tab's branch over `main`. No rule stops anything, so that the record of
/// what was not reviewed is all there is.
fn project() -> Project {
    let p = Project::new();
    p.repo();
    p.git(&["checkout", "-qb", "tab"]);
    p.write("wip.ts", "a\n");
    choose(&p, Set::Blank);
    p
}

fn choose(p: &Project, set: Set) {
    let id = slugify_work_dir(&p.cwd());
    let to = p.rules.target(Some(&id), set, Some(Start::Template));
    p.rules.choose(&id, to).unwrap();
}

/// Of a tab that was cut from `main`.
fn meta() -> Option<Value> {
    Some(json!({"tree": {"mode": "worktree", "branch": "tab", "baseRef": "main"}}))
}

fn missed(effects: &[Effect]) -> Vec<String> {
    let mut all: Vec<String> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Unreviewed(skills) => Some(skills.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    all.sort();
    all.dedup();
    all
}

fn covered(effects: &[Effect]) -> Vec<(String, String)> {
    let of = |e: &Effect| match e {
        Effect::Reviewed { skill, commit } => Some((skill.clone(), commit.clone())),
        _ => None,
    };
    effects.iter().filter_map(of).collect()
}

/// Another branch that changes the CI, and back.
fn sibling(p: &Project, name: &str, from: &str) {
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "wip", "--allow-empty"]);
    p.git(&["checkout", "-qb", name, from]);
    p.write(CI, "on: push\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "ci"]);
    p.git(&["checkout", "-q", "tab"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_is_judged_by_what_it_changed() {
    let both = ["pr-review", "security-audit"];
    let write = format!("mkdir -p .github/workflows && printf 'on: push' > {CI}");
    for command in [
        // The file is made in the same command, after the check has looked.
        format!("{write} && {COMMIT}"),
        format!("{write} && {COMMIT}; false"),
        format!("{write} && {COMMIT} && git checkout -qb renamed"),
        format!("git checkout -qb renamed && {write} && {COMMIT}"),
        // A program that commits.
        format!("printf '%s' \"{write} && {COMMIT}\" > ../ship.sh; sh ../ship.sh"),
        "git cherry-pick other".into(),
        "git merge -q --no-edit other".into(),
    ] {
        let p = project();
        sibling(&p, "other", "tab");
        let effects = p.ran(&mut p.ctx(), &command, meta()).await;
        assert_eq!(missed(&effects), both, "{command}");
    }
    let p = project();
    sibling(&p, "other", "tab");
    p.git(&["reset", "-q", "--hard", "other"]);
    let effects = p
        .ran(&mut p.ctx(), "git revert --no-edit HEAD", meta())
        .await;
    assert_eq!(missed(&effects), both);

    // Many lines, made in the same command.
    let p = project();
    let large = format!("seq 80 > large.ts && {COMMIT}");
    assert_eq!(
        missed(&p.ran(&mut p.ctx(), &large, meta()).await),
        ["pr-review"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_needs_no_review_leaves_no_mark() {
    for command in [
        "git status -s",
        "echo a > a.ts",
        "echo a > a.ts && git add -A && git commit -qm x",
        "seq 80 > notes.md && git add -A && git commit -qm x",
        "git commit -q --allow-empty -m x",
        // The work of others: another branch, and the line it was cut from.
        "git checkout -q other",
        "git checkout -q ahead",
        "git checkout -q ahead && git commit -q --allow-empty -m x",
        "git merge -q --no-edit main",
        "git rebase -q main",
    ] {
        let p = project();
        sibling(&p, "ahead", "tab");
        sibling(&p, "other", "main");
        p.git(&["checkout", "-q", "main"]);
        p.write(".github/workflows/main.yml", "on: push\n");
        p.git(&["add", "-A"]);
        p.git(&["commit", "-qm", "ci on main"]);
        p.git(&["checkout", "-q", "tab"]);
        let effects = p.ran(&mut p.ctx(), command, meta()).await;
        assert!(missed(&effects).is_empty(), "{command}: {effects:?}");
    }
}

/// The review before the commit covers it, also in the next turn, and what was
/// reviewed stays so when it is moved.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_covers_the_commit_it_was_asked_for() {
    let p = project();
    p.write(CI, "on: push\n");
    let mut ctx = p.ctx();
    for skill in ["pr-review", "security-audit"] {
        let at = p.head();
        let effects = p.skill(&mut ctx, skill, true).await;
        assert_eq!(covered(&effects), [(skill.to_string(), at)]);
    }
    let effects = p.ran(&mut p.ctx(), COMMIT, meta()).await;
    assert!(missed(&effects).is_empty(), "{effects:?}");
    let mut both = covered(&effects);
    both.sort();
    let at = p.head();
    let names: Vec<&str> = both.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(names, ["pr-review", "security-audit"]);
    assert!(both.iter().all(|(_, c)| *c == at));

    // The next commit needs its own.
    let more = format!("echo 'on: tag' > {CI} && {COMMIT}");
    let effects = p.ran(&mut p.ctx(), &more, meta()).await;
    assert_eq!(missed(&effects).len(), 2);
    assert!(covered(&effects).is_empty());

    let p = project();
    p.write(CI, "on: push\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "reviewed"]);
    let reviewed = json!({"pr-review": p.head(), "security-audit": p.head()});
    p.git(&["checkout", "-q", "main"]);
    p.write("other.ts", "a\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "main moves"]);
    p.git(&["checkout", "-q", "tab"]);
    let mut had = meta().unwrap();
    had["reviewed"] = reviewed.clone();
    let effects = p.ran(&mut p.ctx(), "git rebase -q main", Some(had)).await;
    assert!(missed(&effects).is_empty(), "{effects:?}");
    let left = missing_reviews(&p.cwd(), "main", "tab", &reviewed).await;
    assert_eq!(left, Some(Vec::new()));
}

/// What was asked of `Skill` and did not run, or is another plugin's, is no
/// review.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_counts_when_it_ran() {
    let p = project();
    choose(&p, Set::Own);
    let project = slugify_work_dir(&p.cwd());
    for w in marvin_practice::sets::WORKING_RULES {
        let on = Some(w.id == "builtin:ship-review");
        let change = marvin_practice::sets::Change {
            on,
            ..Default::default()
        };
        p.rules.change(&project, w.id, &change).unwrap().unwrap();
    }
    p.write(CI, "on: push\n");
    p.git(&["add", "-A"]);
    let refused = async |ctx: &mut DesignCtx| p.bash(ctx, "git commit -m x").await.deny.is_some();
    let mut ctx = p.ctx();
    let input = json!({"skill": "pr-review"});
    p.pre(&mut ctx, "Skill", input.clone()).await;
    p.after(&mut ctx, "Skill", input.clone(), false).await;
    let said_no = json!({"hook_event_name": "PostToolUse", "tool_name": "Skill",
        "tool_input": input, "tool_use_id": "tu-1", "tool_response": {"success": false}});
    after_call(&mut ctx, &p.marks, &said_no).await;
    for plugin in ["other", "marvin-extra"] {
        for skill in ["pr-review", "security-audit"] {
            let effects = p.skill(&mut ctx, &format!("{plugin}:{skill}"), true).await;
            assert!(covered(&effects).is_empty(), "{plugin}");
        }
    }
    p.skill(&mut ctx, "security-audit", true).await;
    assert!(refused(&mut ctx).await, "no pr-review ran");
    p.skill(&mut ctx, "marvin:pr-review", true).await;
    assert!(!refused(&mut ctx).await);
    // A project's own copy takes the place of MARVIN's.
    let mut ctx = p.ctx();
    p.marks.forget_skill_runs(&p.cwd());
    for skill in ["pr-review", "marvin-project-local:security-audit"] {
        assert!(refused(&mut ctx).await);
        p.skill(&mut ctx, skill, true).await;
    }
    assert!(!refused(&mut ctx).await);
}

/// A rule of the user's can ask for another plugin's review by its full name.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_can_name_a_plugins_review() {
    let p = Project::new();
    p.repo();
    let asks = |skill: &str| {
        json!({"tool": "^Bash$", "field": "command", "pattern": "git commit",
            "requireSkillThisSession": [skill]})
    };
    for (rule, runs, lifted) in [
        ("other:pr-review", "other:pr-review", true),
        ("other:pr-review", "pr-review", false),
        ("pr-review", "other:pr-review", false),
        ("pr-review", "pr-review", true),
        ("quill-check", "other:quill-check", true),
    ] {
        p.marks.forget_skill_runs(&p.cwd());
        let row = row(
            "mine",
            "deny",
            json!({"trigger": asks(rule), "message": "First the skill."}),
        );
        p.rows(vec![row]);
        let mut ctx = p.ctx();
        p.skill(&mut ctx, runs, true).await;
        let denied = p.bash(&mut ctx, "git commit -m x").await.deny.is_some();
        assert_eq!(denied, !lifted, "{rule} {runs}");
    }
}

/// The branch as a whole: cut into small commits it is as large as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_branch_is_judged_as_a_whole() {
    let p = project();
    let left = async |reviewed: &Value| missing_reviews(&p.cwd(), "main", "tab", reviewed).await;
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "small"]);
    let none = Value::Null;
    assert_eq!(left(&none).await, Some(vec![]));
    let small = |n: usize| {
        p.write(&format!("src/f{n}.ts"), &"x\n".repeat(30));
        p.git(&["add", "-A"]);
        p.git(&["commit", "-qm", "cut"]);
        p.head()
    };
    let first = small(1);
    let second = small(2);
    assert_eq!(left(&none).await.unwrap(), ["pr-review"]);
    for (at, more) in [(&second, 0), (&first, 0)] {
        let reviewed = json!({"pr-review": at});
        assert_eq!(left(&reviewed).await.unwrap().len(), more, "{at}");
    }
    // Two more small ones after the review are too much together.
    small(3);
    assert_eq!(
        left(&json!({"pr-review": first})).await.unwrap(),
        ["pr-review"]
    );
    assert_eq!(
        left(&json!({"pr-review": "0123456789012345678901234567890123456789"}))
            .await
            .unwrap(),
        ["pr-review"]
    );
    p.write(CI, "on: push\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "ci"]);
    let mut all = left(&json!({"pr-review": p.head()})).await.unwrap();
    all.sort();
    assert_eq!(all, ["security-audit"]);
    // What is put into a merge by hand is work too, and a clean merge is none.
    p.git(&["checkout", "-qb", "side", "main"]);
    p.write("side.ts", "a\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "side"]);
    p.git(&["checkout", "-q", "main"]);
    p.git(&["merge", "-q", "--no-ff", "--no-edit", "side"]);
    p.git(&["checkout", "-q", "tab"]);
    let both = json!({"pr-review": p.head(), "security-audit": p.head()});
    p.git(&["merge", "-q", "--no-edit", "main"]);
    assert_eq!(left(&both).await, Some(vec![]));
    p.git(&["reset", "-q", "--hard", "HEAD~1"]);
    p.git(&["merge", "-q", "--no-commit", "main"]);
    p.write(CI, "on: tag\n");
    p.git(&["add", "-A"]);
    p.git(&["commit", "-qm", "merge"]);
    assert_eq!(left(&both).await.unwrap().len(), 2);
    assert_eq!(
        missing_reviews(&p.cwd(), "no-such", "tab", &none).await,
        None
    );
    assert_eq!(
        missing_reviews("/nonexistent", "main", "tab", &none).await,
        None
    );
}

/// The record on the session.
#[test]
fn a_review_that_ran_takes_its_mark_away() {
    use marvin_settings::brief::Sessions;
    struct One(std::cell::RefCell<Value>);
    impl Sessions for One {
        fn read_meta(&self, _: &str, _: &str) -> Option<Value> {
            Some(self.0.borrow().clone())
        }
        fn update_meta(&self, _: &str, _: &str, patch: Value) -> bool {
            for (k, v) in patch.as_object().unwrap() {
                self.0.borrow_mut()[k] = v.clone();
            }
            true
        }
    }
    let p = Project::new();
    let session = One(json!({"unreviewed": ["pr-review", "security-audit"]}).into());
    let write = |e: Effect| apply(&[e], &session, Some(("proj", "s1")), &p.root, &p.rules);
    write(Effect::SkillRan("pr-review".into()));
    assert_eq!(
        session.0.borrow()["unreviewed"],
        json!(["pr-review", "security-audit"])
    );
    let reviewed = |commit: &str| Effect::Reviewed {
        skill: "pr-review".into(),
        commit: commit.into(),
    };
    write(reviewed("abc"));
    assert_eq!(session.0.borrow()["unreviewed"], json!(["security-audit"]));
    write(reviewed("def"));
    assert_eq!(session.0.borrow()["reviewed"], json!({"pr-review": "def"}));
}
