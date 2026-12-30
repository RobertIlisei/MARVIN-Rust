//! `skills-first.test.ts`, `skills-close.test.ts`,
//! `skills-close-stale.test.ts`, the hook cases of `skill-profiles.test.ts`,
//! `skill-record.test.ts` and `skills-first-line-and-fresh.test.ts`. Reading a
//! brief and the project's settings is `marvin-settings`'.

#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Mutex;

use common::*;
use marvin_hooks::*;
use marvin_settings::brief::{CloseFacts as Skills, Sessions, Stale};
use marvin_settings::profiles;
use serde_json::{Value, json};

const MET: &str = "All done.\n\n**Scope met:** the change ships. Anything else, or should I stop?\n<!-- marvin:scope-met -->";

struct Tab {
    p: Project,
    meta: Mutex<Value>,
}

impl Sessions for Tab {
    fn read_meta(&self, _: &str, _: &str) -> Option<Value> {
        Some(self.meta.lock().unwrap().clone())
    }
    fn update_meta(&self, _: &str, _: &str, patch: Value) -> bool {
        let mut meta = self.meta.lock().unwrap();
        for (k, v) in patch.as_object().unwrap() {
            meta[k] = v.clone();
        }
        true
    }
}

impl Tab {
    fn new(meta: Value) -> Tab {
        Tab {
            p: Project::new(),
            meta: Mutex::new(meta),
        }
    }

    /// A tab whose brief named `required`, `first` of them to run at the start.
    fn briefed(first: &[&str], required: &[&str]) -> Tab {
        Tab::new(
            json!({"skills": {"required": required, "first": first, "seededAt": "2026-01-01T00:00:00.000Z"}}),
        )
    }

    fn turn(&self) -> DesignCtx {
        DesignCtx::new(TurnSetup {
            spine_session: Some(("proj".into(), "s1".into())),
            ..self.p.setup()
        })
    }

    fn get(&self) -> Value {
        self.meta.lock().unwrap().clone()
    }

    fn write_effects(&self, effects: &[Effect]) {
        apply(
            effects,
            self,
            Some(("proj", "s1")),
            &self.p.root,
            &self.p.rules,
        );
    }

    /// The refusal, if any.
    async fn call(&self, ctx: &mut DesignCtx, tool: &str, input: Value) -> Option<String> {
        let said = self
            .p
            .pre_with(ctx, tool, input, Some(self.get()), &[])
            .await;
        self.write_effects(&said.effects);
        said.deny
    }

    async fn edit(&self, ctx: &mut DesignCtx, rel: &str) -> Option<String> {
        self.call(ctx, "Edit", json!({"file_path": self.p.path(rel)}))
            .await
    }

    async fn commit(&self, ctx: &mut DesignCtx) -> Option<String> {
        self.call(ctx, "Bash", json!({"command": "git commit -m x"}))
            .await
    }

    async fn ran(&self, ctx: &mut DesignCtx, skills: &[&str]) {
        for skill in skills {
            let input = json!({"skill": skill});
            assert_eq!(self.call(ctx, "Skill", input.clone()).await, None);
            // A review counts when it has run.
            self.p.after(ctx, "Skill", input, true).await;
        }
    }

    fn settings(&self, v: Value) {
        self.p.write(".marvin/skills.json", &v.to_string());
    }

    fn stage(&self, rels: &[&str]) {
        for rel in rels {
            self.p.write(rel, "x\n");
            self.p.git(&["add", rel]);
        }
    }

    fn facts(&self) -> Option<Skills> {
        profiles::close_facts(&self.p.settings(), self, "proj", "s1", &self.p.root)
    }
}

#[tokio::test]
async fn the_start_skills_gate() {
    let t = Tab::briefed(&["ponytail"], &["ponytail", "pr-review"]);
    let mut ctx = t.turn();
    let deny = t.edit(&mut ctx, "a.ts").await.unwrap();
    assert!(
        deny.contains("`ponytail`")
            && deny.contains("Skill { skill: \"ponytail\" }")
            && !deny.contains("`pr-review`")
    );
    for (tool, input) in [
        ("Read", json!({"file_path": t.p.path("src/a.ts")})),
        ("Grep", json!({"pattern": "x", "path": t.p.cwd()})),
        ("Glob", json!({"pattern": "**/*.ts"})),
        ("Bash", json!({"command": "git status"})),
        ("mcp__marvin-graph__graph_search", json!({"query": "x"})),
        ("TodoWrite", json!({"todos": []})),
        ("mcp__marvin-memory__remember", json!({"name": "x"})),
        ("mcp__marvin-backlog__backlog_add", json!({"title": "x"})),
        (
            "Write",
            json!({"file_path": "/tmp/elsewhere/notes.md", "content": "x"}),
        ),
    ] {
        assert_eq!(t.call(&mut ctx, tool, input).await, None, "{tool}");
    }
    t.ran(&mut ctx, &["ponytail:ponytail"]).await;
    assert_eq!(t.edit(&mut ctx, "a.ts").await, None);
    assert_eq!(t.commit(&mut t.turn()).await, None);
}

#[tokio::test]
async fn two_refusals_a_session_when_it_gives_way_unless_strict() {
    let t = Tab::briefed(&["ponytail"], &["ponytail"]);
    t.p.gives_way("builtin:skills-first");
    assert!(t.edit(&mut t.turn(), "a.ts").await.is_some());
    assert!(t.edit(&mut t.turn(), "a.ts").await.is_some());
    assert_eq!(t.get()["skills"]["firstBlocks"], 2);
    assert_eq!(t.edit(&mut t.turn(), "a.ts").await, None);
    for (setting, strict) in [
        (json!({"strict": "true"}), false),
        (json!({"strict": true}), true),
    ] {
        let t = Tab::briefed(&["ponytail"], &["ponytail"]);
        t.p.gives_way("builtin:skills-first");
        t.settings(setting);
        for _ in 0..2 {
            assert!(t.edit(&mut t.turn(), "a.ts").await.is_some());
        }
        assert_eq!(t.edit(&mut t.turn(), "a.ts").await.is_some(), strict);
        if strict {
            let deny = t.commit(&mut t.turn()).await.unwrap();
            assert!(
                deny.contains("Practice pane") && deny.contains("no brake"),
                "{deny}"
            );
        }
    }
}

#[tokio::test]
async fn who_the_gate_leaves_alone() {
    for meta in [
        json!({}),
        json!({"skills": {"required": ["ponytail"], "seededAt": "x"}}),
        json!({"skills": {"required": ["ponytail"], "first": [], "seededAt": "x"}}),
    ] {
        let t = Tab::new(meta);
        assert_eq!(t.edit(&mut t.turn(), "a.ts").await, None);
    }
    // A subagent, measure mode and a lowered or retired row.
    let t = Tab::briefed(&["ponytail"], &["ponytail"]);
    let settings = t.p.settings();
    let facts = SessionFacts {
        meta: Some(t.get()),
        seeded_open: Vec::new(),
        settings: &settings,
    };
    let event = json!({"hook_event_name": "PreToolUse", "tool_name": "Edit", "agent_id": "a1",
        "tool_input": {"file_path": t.p.path("a.ts")}});
    let answer = said(pre_tool_use(&mut t.turn(), &t.p.marks, &facts, &event).await);
    assert!(answer.deny.is_none_or(|d| !d.contains("ponytail")));
    let mut measure = DesignCtx::new(TurnSetup {
        mode: Mode::Measure,
        spine_session: Some(("proj".into(), "s1".into())),
        ..t.p.setup()
    });
    assert_eq!(t.edit(&mut measure, "a.ts").await, None);
    for (tier, status) in [("nudge", "active"), ("deny", "retired")] {
        t.p.rows(vec![row(
            "builtin:skills-first",
            tier,
            json!({"builtin": true, "status": status}),
        )]);
        assert_eq!(t.edit(&mut t.turn(), "a.ts").await, None, "{tier} {status}");
    }
}

fn owed(required: &[&str]) -> Skills {
    Skills {
        required: required.iter().map(|s| s.to_string()).collect(),
        used: Vec::new(),
        unavailable: Vec::new(),
        blocks: 0.0,
        strict: false,
        optional: Vec::new(),
        stale: Vec::new(),
        locked: None,
        via: None,
    }
}

fn not_used(names: &[&str]) -> String {
    let lines: Vec<String> = names
        .iter()
        .map(|n| format!("Skill not used: {n} — not needed"))
        .collect();
    format!("{MET}\n{}", lines.join("\n"))
}

#[test]
fn the_close_names_what_never_ran() {
    let two = owed(&["ponytail", "ux-review"]);
    let block = decide_skill_close(MET, &two).block.unwrap().reason;
    for part in ["`ponytail`", "`ux-review`", "Skill not used:"] {
        assert!(block.contains(part), "{block}");
    }
    assert!(decide_skill_close("Still working.", &two).block.is_none());
    let mut used = two.clone();
    used.used = used.required.clone();
    assert!(decide_skill_close(MET, &used).block.is_none());
    let both = decide_skill_close(&not_used(&["ponytail", "ux-review"]), &two);
    assert!(both.block.is_none());
    assert_eq!(both.waived, ["ponytail", "ux-review"]);
    let one = decide_skill_close(&not_used(&["ponytail"]), &two)
        .block
        .unwrap()
        .reason;
    assert!(one.contains("`ux-review`"));
    let mut gone = two.clone();
    gone.unavailable = vec!["ux-review".into()];
    let r = decide_skill_close(MET, &gone);
    assert_eq!(r.unavailable, ["ux-review"]);
    assert!(!r.block.unwrap().reason.contains("`ux-review`"));
}

#[test]
fn strict_waivers_and_stale_reviews() {
    let mut strict = owed(&["ponytail", "ponytail-review"]);
    strict.strict = true;
    strict.optional = vec!["ponytail-review".into()];
    let r = decide_skill_close(&not_used(&["ponytail", "ponytail-review"]), &strict);
    assert_eq!(r.waived, ["ponytail-review"]);
    assert!(r.block.unwrap().reason.contains("`ponytail`"));
    strict.optional.push("ponytail".into());
    assert!(
        decide_skill_close(&not_used(&["ponytail", "ponytail-review"]), &strict)
            .block
            .is_none()
    );

    let mut stale = owed(&["pr-review", "ux-review"]);
    stale.stale = vec![Stale {
        name: "pr-review".into(),
        ran_at: "2026-11-28T10:00:00.000Z".into(),
        edit_at: "2026-11-28T10:05:00.000Z".into(),
    }];
    let text = decide_skill_close(MET, &stale).block.unwrap().reason;
    for part in [
        "`pr-review`",
        "ran before your last edit at",
        "run it again",
        "`ux-review`",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert!(
        decide_skill_close(&not_used(&["pr-review", "ux-review"]), &stale)
            .block
            .is_none()
    );
    stale.strict = true;
    assert!(decide_skill_close(MET, &stale).block.unwrap().reason != text);
}

fn stop(
    t: &Tab,
    ctx: &mut DesignCtx,
    text: &str,
    facts: &Skills,
    active: bool,
    machine: bool,
) -> PreAnswer {
    let read = || Some(facts.clone());
    let answer = turn_close(
        ctx,
        &CloseFacts {
            last_message: text,
            stop_hook_active: active,
            turn: TurnFacts {
                machine_turn: machine,
                mode: "agent".into(),
                ..TurnFacts::default()
            },
            backlog: None,
            skills: Some(&read),
        },
    );
    t.write_effects(&answer.effects);
    answer
}

fn blocked(a: &PreAnswer) -> bool {
    a.output["decision"] == "block"
}

#[test]
fn the_skills_stop_hook() {
    let t = Tab::briefed(&[], &["ponytail"]);
    t.p.gives_way("builtin:skills-named");
    let mut ctx = t.turn();
    let facts = owed(&["ponytail"]);
    let first = stop(&t, &mut ctx, MET, &facts, false, false);
    assert!(blocked(&first));
    assert!(
        first.output["reason"]
            .as_str()
            .unwrap()
            .contains("`ponytail`")
    );
    // It is a gate: it holds under `stop_hook_active` and on a machine turn.
    assert!(blocked(&stop(&t, &mut ctx, MET, &facts, true, true)));
    assert_eq!(t.get()["skills"]["blocks"], 2);
    let spent = Skills {
        blocks: 2.0,
        ..facts.clone()
    };
    assert!(!blocked(&stop(
        &t,
        &mut t.turn(),
        MET,
        &spent,
        false,
        false
    )));
    let strict = Skills {
        strict: true,
        blocks: 9.0,
        ..facts.clone()
    };
    let mut ctx = t.turn();
    for _ in 0..5 {
        assert!(blocked(&stop(&t, &mut ctx, MET, &strict, false, false)));
    }
    assert!(!blocked(&stop(
        &t,
        &mut t.turn(),
        &not_used(&["ponytail"]),
        &facts,
        false,
        false
    )));
    assert!(!blocked(&stop(
        &t,
        &mut t.turn(),
        "Still going?",
        &facts,
        false,
        false
    )));
    let mut measure = DesignCtx::new(TurnSetup {
        mode: Mode::Measure,
        ..t.p.setup()
    });
    assert!(!blocked(&stop(&t, &mut measure, MET, &facts, false, false)));
    for (tier, status) in [("nudge", "active"), ("deny", "retired")] {
        t.p.rows(vec![row(
            "builtin:skills-named",
            tier,
            json!({"builtin": true, "status": status}),
        )]);
        assert!(
            !blocked(&stop(&t, &mut t.turn(), MET, &strict, false, false)),
            "{tier} {status}"
        );
    }
}

fn path_rule(paths: Value) -> Value {
    row(
        "r-skill-path",
        "deny",
        json!({"message": "practice rule: run ponytail before committing a migration.",
        "trigger": {"tool": "^Bash$", "field": "command", "pattern": "\\bgit\\b[^|;&\\n]*\\bcommit\\b",
            "paths": paths, "requireSkillThisSession": ["ponytail"]}}),
    )
}

#[tokio::test]
async fn a_rule_that_wants_a_skill_on_paths() {
    let t = Tab::new(json!({}));
    t.p.repo();
    t.p.rows(vec![path_rule(json!(["db/migrations/**"]))]);
    t.stage(&["src/a.ts"]);
    let mut ctx = t.turn();
    assert_eq!(t.commit(&mut ctx).await, None);
    t.stage(&["db/migrations/002_add.sql"]);
    // The ship review answers first on a boundary path.
    t.ran(&mut ctx, &["pr-review", "security-audit"]).await;
    for _ in 0..2 {
        assert!(t.commit(&mut ctx).await.unwrap().contains("run ponytail"));
    }
    assert_eq!(t.commit(&mut ctx).await, None);
    assert_eq!(t.p.counter("r-skill-path", "bypasses"), 1);
    let ls = json!({"command": "ls db/migrations"});
    assert_eq!(t.call(&mut t.turn(), "Bash", ls).await, None);
    let mut ctx = t.turn();
    t.ran(
        &mut ctx,
        &["pr-review", "security-audit", "ponytail:ponytail"],
    )
    .await;
    assert_eq!(t.commit(&mut ctx).await, None);
    assert_eq!(
        t.get()["skillsRun"],
        json!(["pr-review", "security-audit", "ponytail"])
    );
}

#[test]
fn a_rule_file_is_clamped() {
    let t = Tab::new(json!({}));
    let mut paths: Vec<Value> = (0..60).map(|i| format!("d{i}/**").into()).collect();
    paths.push(7.into());
    let mut rule = path_rule(paths.into());
    rule["trigger"]["requireSkillThisSession"] = json!(["ponytail", "bad name!", 5]);
    t.p.rows(vec![rule]);
    let trigger = t.p.rules.read()[0]["trigger"].clone();
    assert_eq!(trigger["paths"].as_array().unwrap().len(), 20);
    assert_eq!(trigger["requireSkillThisSession"], json!(["ponytail"]));
}

fn profiles_config(extra: Value) -> Value {
    let mut config = json!({"profiles": {
        "ui": {"paths": ["apps/web/src/**/*.tsx", "apps/web/src/**/*.css"], "first": ["design-system"],
            "before_commit": ["unslop", "ux-review"], "after_last_edit": ["frontend-design"]},
        "boundary": {"paths": ["**/security/**", ".gitlab-ci.yml"], "before_commit": ["security-audit", "pr-review"]}}});
    for (k, v) in extra.as_object().unwrap() {
        config[k] = v.clone();
    }
    config
}

fn profiled(extra: Value) -> Tab {
    let t = Tab::new(json!({}));
    t.p.repo();
    t.settings(profiles_config(extra));
    t
}

#[tokio::test]
async fn a_commit_owes_the_profile_skills() {
    let t = profiled(json!({}));
    t.stage(&["apps/web/src/a.tsx", "apps/web/src/b.css", "README.md"]);
    let mut ctx = t.turn();
    let deny = t.commit(&mut ctx).await.unwrap();
    for part in [
        "design-system",
        "unslop",
        "ux-review",
        "frontend-design",
        "profile `ui`",
        "apps/web/src/a.tsx",
        "apps/web/src/b.css",
        "not any of them",
    ] {
        assert!(deny.contains(part), "{part}: {deny}");
    }
    assert!(!deny.contains("README.md") && !deny.contains("security-audit"));
    t.ran(&mut ctx, &["design-system", "unslop", "ux-review"])
        .await;
    let partial = t.commit(&mut ctx).await.unwrap();
    assert!(
        partial.contains("Skill { skill: \"frontend-design\" }")
            && !partial.contains("Skill { skill: \"unslop\" }")
    );
    t.ran(&mut ctx, &["frontend-design"]).await;
    assert_eq!(t.commit(&mut ctx).await, None);
    assert_eq!(t.commit(&mut t.turn()).await, None);
}

#[tokio::test]
async fn profile_brakes_and_the_cases_it_stays_out_of() {
    let t = profiled(json!({}));
    t.p.gives_way("builtin:skills-first");
    t.stage(&["README.md", "apps/api/src/A.java"]);
    assert_eq!(t.commit(&mut t.turn()).await, None);
    t.stage(&["apps/web/src/a.tsx"]);
    for _ in 0..2 {
        assert!(t.commit(&mut t.turn()).await.is_some());
    }
    assert_eq!(t.get()["skillProfiles"]["blocks"], 2);
    assert_eq!(t.commit(&mut t.turn()).await, None);

    let strict = profiled(json!({"strict": true}));
    strict.stage(&["apps/web/src/a.tsx"]);
    for _ in 0..5 {
        assert!(
            strict
                .commit(&mut strict.turn())
                .await
                .unwrap()
                .contains("Strict mode")
        );
    }
    std::fs::remove_dir_all(strict.p.root.join(".git")).unwrap();
    assert_eq!(strict.commit(&mut strict.turn()).await, None);

    let plain = Tab::new(json!({}));
    plain.p.repo();
    plain.settings(json!({"strict": true}));
    plain.stage(&["apps/web/src/a.tsx"]);
    assert_eq!(plain.commit(&mut plain.turn()).await, None);
}

#[tokio::test]
async fn names_of_profiles_and_files() {
    // The ship review answers first on a boundary path, so its skills run and
    // this boundary profile asks for one of its own.
    let mut config = profiles_config(json!({}));
    config["profiles"]["boundary"]["before_commit"] = json!(["threat-model"]);
    let t = profiled(json!({"profiles": config["profiles"]}));
    t.stage(&["apps/web/src/a.tsx", "services/security/auth.ts"]);
    let mut ctx = t.turn();
    t.ran(&mut ctx, &["pr-review", "security-audit"]).await;
    let deny = t.commit(&mut ctx).await.unwrap();
    for part in [
        "profile `ui`",
        "profile `boundary`",
        "threat-model",
        "services/security/auth.ts",
    ] {
        assert!(deny.contains(part), "{deny}");
    }
    let many = Tab::new(json!({}));
    many.p.repo();
    many.settings(json!({"profiles": {"ui": {"paths": ["src/**"], "before_commit": ["x"]}}}));
    let rels: Vec<String> = (0..8).map(|i| format!("src/f{i}.ts")).collect();
    many.stage(&rels.iter().map(String::as_str).collect::<Vec<_>>());
    let mut ctx = many.turn();
    many.ran(&mut ctx, &["pr-review"]).await;
    assert!(many.commit(&mut ctx).await.unwrap().contains("and 3 more"));
}

#[tokio::test]
async fn a_profile_start_skill_and_what_is_recorded() {
    let t = profiled(json!({}));
    let mut ctx = t.turn();
    let deny = t.edit(&mut ctx, "apps/web/src/a.tsx").await.unwrap();
    assert!(
        deny.contains("Skill { skill: \"design-system\" }")
            && deny.contains("profile `ui`")
            && !deny.contains("unslop")
    );
    assert_eq!(t.edit(&mut ctx, "apps/api/src/A.java").await, None);
    t.ran(&mut ctx, &["design-system"]).await;
    assert_eq!(t.edit(&mut ctx, "apps/web/src/a.tsx").await, None);
    assert_eq!(t.edit(&mut ctx, ".marvin/plans/p.md").await, None);
    assert_eq!(
        t.call(
            &mut ctx,
            "Edit",
            json!({"file_path": "/tmp/elsewhere/x.tsx"})
        )
        .await,
        None
    );
    let edited = t.get()["skillProfiles"]["editedAt"].clone();
    let mut keys: Vec<&String> = edited.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["apps/api/src/A.java", "apps/web/src/a.tsx"]);
    t.stage(&["apps/web/src/a.tsx", "apps/web/src/b.tsx"]);
    t.ran(&mut ctx, &["unslop", "ux-review", "frontend-design"])
        .await;
    assert_eq!(t.commit(&mut ctx).await, None);
    let after = t.get()["skillProfiles"]["editedAt"].clone();
    assert_eq!(after["apps/web/src/a.tsx"], edited["apps/web/src/a.tsx"]);
    assert!(
        after["apps/web/src/b.tsx"].as_str().unwrap()
            < edited["apps/web/src/a.tsx"].as_str().unwrap()
    );
}

#[tokio::test]
async fn a_closing_review_goes_stale_with_the_next_edit() {
    let t = Tab::new(json!({}));
    t.p.repo();
    t.settings(json!({"profiles": {"ui": {"paths": ["apps/web/**"], "after_last_edit": ["frontend-design"]}}}));
    t.stage(&["apps/web/a.tsx"]);
    let mut ctx = t.turn();
    let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
    t.ran(&mut ctx, &["frontend-design"]).await;
    assert_eq!(t.commit(&mut ctx).await, None);
    pause();
    assert_eq!(t.edit(&mut ctx, "apps/web/a.tsx").await, None);
    let deny = t.commit(&mut ctx).await.unwrap();
    assert!(deny.contains("ran before your last edit at"), "{deny}");
    pause();
    t.ran(&mut ctx, &["frontend-design"]).await;
    assert_eq!(t.commit(&mut ctx).await, None);
}

#[tokio::test]
async fn the_brief_edit_clock() {
    let t = Tab::briefed(&[], &["pr-review", "ponytail"]);
    t.p.repo();
    t.settings(json!({"after_last_edit": ["pr-review"]}));
    let mut ctx = t.turn();
    t.ran(&mut ctx, &["pr-review", "ponytail"]).await;
    let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
    let stale = |t: &Tab| !t.facts().unwrap().stale.is_empty();
    pause();
    assert_eq!(t.edit(&mut ctx, ".marvin/plans/x.md").await, None);
    assert!(!stale(&t));
    assert_eq!(t.edit(&mut ctx, "src/a.ts").await, None);
    assert!(stale(&t));
    assert_eq!(t.facts().unwrap().used, ["ponytail"]);
    pause();
    t.ran(&mut ctx, &["pr-review"]).await;
    assert!(!stale(&t));
    // A commit of code after the review counts as an edit; one of prose does not.
    pause();
    t.stage(&["README.md"]);
    assert_eq!(t.commit(&mut ctx).await, None);
    assert!(!stale(&t));
    t.p.git(&["commit", "-qm", "docs"]);
    t.stage(&["src/b.ts"]);
    assert_eq!(t.commit(&mut ctx).await, None);
    assert!(stale(&t));
}

#[test]
fn what_a_tab_owes_at_the_close() {
    let facts_after = |config: Value, files: &[&str]| {
        let t = Tab::new(json!({}));
        t.settings(config);
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        t.write_effects(&[Effect::EditedPaths(files)]);
        t.facts()
    };
    let close = json!(["verification-before-completion"]);
    assert!(facts_after(json!({"strict": true}), &["apps/web/src/a.tsx"]).is_none());
    let both = facts_after(
        profiles_config(json!({"close": close})),
        &["apps/web/src/a.tsx"],
    )
    .unwrap();
    let mut required = both.required.clone();
    required.sort();
    assert_eq!(
        required,
        [
            "design-system",
            "frontend-design",
            "unslop",
            "ux-review",
            "verification-before-completion"
        ]
    );
    let text = decide_skill_close(MET, &both).block.unwrap().reason;
    assert!(
        text.contains("profile `ui`") && text.contains("`close` list"),
        "{text}"
    );
    let readme = facts_after(profiles_config(json!({"close": close})), &["README.md"]).unwrap();
    assert_eq!(readme.required, ["verification-before-completion"]);

    let one = json!({"profiles": {"ui": {"paths": ["apps/web/**"], "before_commit": ["unslop"]}}});
    let loose = facts_after(one.clone(), &["apps/web/src/a.tsx"]).unwrap();
    let said = not_used(&["unslop"]);
    let r = decide_skill_close(&said, &loose);
    assert_eq!((r.block, r.waived), (None, vec!["unslop".to_string()]));
    assert!(locked_waiver_requests(&said, &loose).is_empty());
    let mut strict = one;
    strict["strict"] = true.into();
    strict["optional"] = json!(["unslop"]);
    let strict = facts_after(strict, &["apps/web/src/a.tsx"]).unwrap();
    let r = decide_skill_close(&said, &strict);
    assert!(r.waived.is_empty() && r.block.is_some());
    assert_eq!(
        locked_waiver_requests(&said, &strict),
        [("unslop".to_string(), "not needed".to_string())]
    );
}

#[test]
fn a_waiver_request_is_recorded() {
    let t = Tab::new(json!({}));
    t.settings(json!({"strict": true, "profiles": {"ui": {"paths": ["apps/web/**"], "before_commit": ["unslop"]}}}));
    t.write_effects(&[Effect::EditedPaths(vec!["apps/web/src/a.tsx".into()])]);
    let facts = t.facts().unwrap();
    let mut ctx = t.turn();
    stop(
        &t,
        &mut ctx,
        "Cannot commit.\nSkill not used: unslop — copy-only change",
        &facts,
        false,
        false,
    );
    assert_eq!(
        t.get()["skillProfiles"]["waiverRequests"][0]["skill"],
        "unslop"
    );
    for _ in 0..4 {
        assert!(blocked(&stop(
            &t,
            &mut ctx,
            &not_used(&["unslop"]),
            &facts,
            false,
            false
        )));
    }
}

/// `skills-close.test.ts`: when the list cannot be read there is nothing to
/// hold the close to.
#[test]
fn a_read_failure_never_blocks_a_close() {
    let t = Tab::briefed(&[], &["pr-review"]);
    let mut ctx = t.turn();
    let read = || None;
    let answer = turn_close(
        &mut ctx,
        &CloseFacts {
            last_message: MET,
            stop_hook_active: false,
            turn: TurnFacts {
                mode: "agent".into(),
                ..TurnFacts::default()
            },
            backlog: None,
            skills: Some(&read),
        },
    );
    assert!(!blocked(&answer), "{:?}", answer.output);
}
