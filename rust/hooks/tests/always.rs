//! ADR-0158: the rules that stop every time. What lifts each of them, and
//! that a call goes by, counted and said, when nothing can.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_base::projects::slugify_work_dir;
use marvin_hooks::*;
use marvin_practice::sets::{Change, Set, Start};
use marvin_settings::brief::CloseFacts as Skills;
use marvin_settings::slash;
use serde_json::{Value, json};

const FIRST: &str = "builtin:graphify-first";
const DRIFT: &str = "builtin:graph-drift-deny";
const IMPACT: &str = "builtin:ship-impact";
const REVIEW: &str = "builtin:ship-review";
const ADVISOR: &str = "builtin:advisor-on-adr";
const SPINE: &str = "builtin:plan-spine";
const NAMED: &str = "builtin:skills-named";
const START: &str = "builtin:skills-first";

const MET: &str = "All done.\n\n**Scope met:** the change ships.\n<!-- marvin:scope-met -->";

/// A repository with a graph and a change on a sign-in path, where `id` is the
/// only rule that is on.
fn only(id: &str) -> Project {
    let p = Project::new();
    p.repo();
    p.graph();
    p.write("src/auth/login.ts", "export const a = 1;\n");
    p.git(&["add", "src/auth"]);
    let project = slugify_work_dir(&p.cwd());
    let blank = p.rules.target(Some(&project), Set::Own, Some(Start::Blank));
    p.rules.choose(&project, blank).unwrap();
    let on = Change {
        on: Some(true),
        ..Change::default()
    };
    p.rules.change(&project, id, &on).unwrap().unwrap();
    assert!(p.rules.gate(&project, id).always(), "{id}");
    p
}

fn turn(p: &Project) -> DesignCtx {
    DesignCtx::new(TurnSetup {
        spine_session: Some(("proj".into(), "s1".into())),
        ..p.setup()
    })
}

/// The skills the program said it has.
fn installed(p: &Project, names: &[&str]) {
    let list: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "description": "", "argumentHint": ""}))
        .collect();
    slash::save(
        &p.settings(),
        "proj",
        &Value::Array(list),
        "2026-01-02T03:04:05.006Z",
    );
}

/// The call that breaks the rule.
fn breaks(p: &Project, id: &str) -> (&'static str, Value) {
    match id {
        FIRST => ("Read", json!({"file_path": p.path("src/a.ts")})),
        DRIFT => ("Read", json!({"file_path": p.path("src/new.ts")})),
        ADVISOR | START => ("Edit", json!({"file_path": p.path("src/auth/login.ts")})),
        _ => ("Bash", json!({"command": "git commit -m x"})),
    }
}

/// The call that lifts it.
fn lifts(id: &str) -> Vec<(&'static str, Value)> {
    match id {
        FIRST | DRIFT => vec![("mcp__marvin-graph__graph_search", json!({"query": "a"}))],
        IMPACT => vec![("mcp__marvin-graph__graph_change_impact", json!({}))],
        REVIEW => vec![
            ("Skill", json!({"skill": "pr-review"})),
            ("Skill", json!({"skill": "security-audit"})),
        ],
        ADVISOR => vec![(
            "Agent",
            json!({"subagent_type": "advisor", "description": "advisor: sign-in"}),
        )],
        SPINE => vec![(
            "TodoWrite",
            json!({"todos": [{"content": "[1] a", "status": "completed"}]}),
        )],
        _ => vec![("Skill", json!({"skill": "ponytail"}))],
    }
}

/// What must have happened before the call breaks the rule.
async fn ready(p: &Project, ctx: &mut DesignCtx, id: &str) {
    match id {
        DRIFT => {
            for i in 0..30 {
                let file = json!({"file_path": p.path(&format!("src/f{i}.ts"))});
                p.allowed(ctx, "Read", file).await;
            }
        }
        SPINE => {
            let commit = json!({"command": "git commit -m first"});
            p.allowed(ctx, "Bash", commit).await;
        }
        _ => {}
    }
}

/// The call as the session makes it, or a subagent of it.
async fn call(p: &Project, ctx: &mut DesignCtx, tool: &str, input: &Value, agent: bool) -> Said {
    let settings = p.settings();
    let facts = SessionFacts {
        meta: Some(json!({"skills": {"required": ["ponytail"], "first": ["ponytail"]}})),
        seeded_open: vec!["[1] a".into()],
        settings: &settings,
    };
    let mut event = json!({"hook_event_name": "PreToolUse", "tool_name": tool,
        "tool_input": input, "tool_use_id": "tu-1"});
    if agent {
        event["agent_id"] = "a1".into();
    }
    let mut said = said(pre_tool_use(ctx, &p.marks, &facts, &event).await);
    if tool == "Skill" && said.deny.is_none() {
        let after = p.after(ctx, tool, input.clone(), true).await;
        said.effects.extend(after);
    }
    said
}

fn passed(said: &Said, id: &str) -> usize {
    let bypass = Effect::RuleFired {
        id: id.into(),
        bypass: true,
    };
    said.effects.iter().filter(|e| **e == bypass).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn no_number_of_tries_passes_and_the_way_out_does() {
    for id in [FIRST, DRIFT, IMPACT, REVIEW, ADVISOR, SPINE, START] {
        let p = only(id);
        let mut ctx = turn(&p);
        ready(&p, &mut ctx, id).await;
        let (tool, input) = breaks(&p, id);
        for n in 0..5 {
            let deny = call(&p, &mut ctx, tool, &input, false).await.deny;
            let deny = deny.unwrap_or_else(|| panic!("{id} let try {n} pass"));
            assert!(deny.contains("stops every time"), "{id}: {deny}");
            assert!(deny.contains("lifts it"), "{id}: {deny}");
            for promise in ["refusals", "MARVIN_DESIGN_HOOKS"] {
                assert!(!deny.contains(promise), "{id} says {promise}: {deny}");
            }
        }
        // The start skill is read from the session's record, not from the turn.
        if id == START {
            continue;
        }
        for (tool, input) in lifts(id) {
            let said = call(&p, &mut ctx, tool, &input, false).await;
            assert_eq!(said.deny, None, "{id}");
        }
        let said = call(&p, &mut ctx, tool, &input, false).await;
        assert_eq!((said.deny.as_ref(), passed(&said, id)), (None, 0), "{id}");
    }
}

/// The calls of a turn that cannot meet the rule, and what they were told.
async fn goes_by(p: &Project, ctx: &mut DesignCtx, id: &str) -> String {
    ready(p, ctx, id).await;
    let (tool, input) = breaks(p, id);
    let first = call(p, ctx, tool, &input, false).await;
    assert_eq!((first.deny.as_ref(), passed(&first, id)), (None, 1), "{id}");
    let told = first.context.clone().unwrap();
    assert!(told.contains(&format!("[{id}, let through]")), "{told}");
    assert!(first.kinds().contains(&"rule.cannot.be.met".to_string()));
    // Said and counted once in a turn.
    let again = call(p, ctx, tool, &input, false).await;
    assert_eq!((again.deny.as_ref(), passed(&again, id)), (None, 0), "{id}");
    assert!(!again.context.unwrap_or_default().contains("let through"));
    told
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_graph_the_call_goes_by() {
    for id in [FIRST, DRIFT, IMPACT] {
        let p = only(id);
        let mut ctx = turn(&p);
        ctx.loaded.graph = false;
        let told = goes_by(&p, &mut ctx, id).await;
        assert!(told.contains("did not start"), "{told}");

        std::fs::remove_file(p.path("graphify-out/graph.json")).unwrap();
        let told = goes_by(&p, &mut turn(&p), id).await;
        assert!(told.contains("no code graph"), "{told}");
        // Where nothing is refused there is nothing to say.
        let mut measured = DesignCtx::new(TurnSetup {
            mode: Mode::Measure,
            ..p.setup()
        });
        ready(&p, &mut measured, id).await;
        let (tool, input) = breaks(&p, id);
        let said = call(&p, &mut measured, tool, &input, false).await;
        assert_eq!((said.context, passed_all(&said.effects)), (None, 0), "{id}");
    }
}

fn passed_all(effects: &[Effect]) -> usize {
    let fired = |e: &&Effect| matches!(e, Effect::RuleFired { .. });
    effects.iter().filter(fired).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_advisor_or_a_task_list_the_call_goes_by() {
    let p = only(ADVISOR);
    let mut ctx = turn(&p);
    ctx.loaded.advisor = false;
    let told = goes_by(&p, &mut ctx, ADVISOR).await;
    assert!(told.contains("nobody was consulted"), "{told}");

    // A plan without open steps asks for nothing, so nothing is let through.
    let p = only(SPINE);
    let mut ctx = turn(&p);
    ctx.loaded.task_list = false;
    ready(&p, &mut ctx, SPINE).await;
    let said = p
        .pre(&mut ctx, "Bash", json!({"command": "git commit -m x"}))
        .await;
    assert_eq!((said.deny.as_ref(), passed(&said, SPINE)), (None, 0));
    let mut ctx = turn(&p);
    ctx.loaded.task_list = false;
    let told = goes_by(&p, &mut ctx, SPINE).await;
    assert!(told.contains("no `TodoWrite`"), "{told}");
}

fn unreviewed(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Unreviewed(skills) => Some(skills.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_that_is_not_installed_goes_by_and_stays_on_record() {
    let (tool, commit) = ("Bash", json!({"command": "git commit -m x"}));
    // One of the two is there: that one is still asked for.
    let p = only(REVIEW);
    installed(&p, &["pr-review"]);
    let mut ctx = turn(&p);
    let said = call(&p, &mut ctx, tool, &commit, false).await;
    assert!(said.deny.unwrap().contains("skill: \"pr-review\""));
    let review = json!({"skill": "pr-review"});
    let told = call(&p, &mut ctx, "Skill", &review, false).await.context;
    assert!(told.unwrap().contains("`security-audit`"));
    let said = call(&p, &mut ctx, tool, &commit, false).await;
    assert_eq!(said.deny, None);
    assert_eq!(unreviewed(&said.effects), ["security-audit"]);

    let p = only(REVIEW);
    installed(&p, &["something-else"]);
    let said = call(&p, &mut turn(&p), tool, &commit, false).await;
    assert_eq!((said.deny.as_ref(), passed(&said, REVIEW)), (None, 1));
    assert!(said.context.unwrap().contains("not reviewed"));
    assert_eq!(unreviewed(&said.effects).len(), 2);
}

/// Another plugin's skill of that name does not lift the rule, so it is no
/// review to ask for either.
#[tokio::test(flavor = "multi_thread")]
async fn another_plugins_copy_of_a_review_is_not_an_installed_one() {
    let (tool, commit) = ("Bash", json!({"command": "git commit -m x"}));
    let p = only(REVIEW);
    installed(&p, &["toolbox:pr-review", "marvin:security-audit"]);
    let mut ctx = turn(&p);
    let said = call(&p, &mut ctx, tool, &commit, false).await;
    let deny = said.deny.unwrap();
    assert!(deny.contains("skill: \"security-audit\""), "{deny}");
    assert!(!deny.contains("skill: \"pr-review\""), "{deny}");
    let audit = json!({"skill": "marvin:security-audit"});
    call(&p, &mut ctx, "Skill", &audit, false).await;
    let said = call(&p, &mut ctx, tool, &commit, false).await;
    assert_eq!(said.deny, None);
    assert_eq!(unreviewed(&said.effects), ["pr-review"]);

    for own in ["pr-review", "marvin-project-local:pr-review"] {
        let p = only(REVIEW);
        installed(&p, &[own, "security-audit"]);
        let said = call(&p, &mut turn(&p), tool, &commit, false).await;
        assert!(said.deny.unwrap().contains("skill: \"pr-review\""), "{own}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_skill_that_is_not_installed_goes_by() {
    let p = only(START);
    installed(&p, &["something-else"]);
    let told = goes_by(&p, &mut turn(&p), START).await;
    assert!(told.contains("`ponytail`"), "{told}");

    // A file the program skips is no skill either.
    let p = only(START);
    p.write(".marvin/skills/ponytail/SKILL.md", "no front matter\n");
    installed(&p, &["something-else"]);
    let told = goes_by(&p, &mut turn(&p), START).await;
    assert!(told.contains("`ponytail`"), "{told}");
}

fn close(ctx: &mut DesignCtx, text: &str, skills: Option<&Skills>, open: &[&str]) -> PreAnswer {
    let read = || skills.cloned();
    turn_close(
        ctx,
        &CloseFacts {
            last_message: text,
            stop_hook_active: true,
            turn: TurnFacts {
                mode: "agent".into(),
                seeded_open: open.iter().map(|s| s.to_string()).collect(),
                ..TurnFacts::default()
            },
            backlog: None,
            skills: Some(&read),
        },
    )
}

fn bypasses(answer: &PreAnswer) -> usize {
    let bypass = |e: &&Effect| matches!(e, Effect::RuleFired { bypass: true, .. });
    answer.effects.iter().filter(bypass).count()
}

#[test]
fn a_close_is_held_until_the_plan_or_the_skills_are_settled() {
    let owed = Skills {
        required: vec!["ponytail".into()],
        used: Vec::new(),
        unavailable: Vec::new(),
        blocks: 9.0,
        strict: false,
        optional: Vec::new(),
        stale: Vec::new(),
        locked: None,
        via: None,
    };
    let held = |answer: &PreAnswer| {
        let reason = answer.output["reason"].as_str().unwrap_or_default();
        assert!(!reason.contains("refusals"), "{reason}");
        answer.output["decision"] == "block" && reason.contains("lifts it")
    };
    let p = only(SPINE);
    let mut ctx = turn(&p);
    for _ in 0..5 {
        assert!(held(&close(&mut ctx, MET, None, &["[1] a"])));
    }
    assert!(!held(&close(&mut ctx, MET, None, &[])));
    assert!(!held(&close(
        &mut ctx,
        "Step 1 is still open.",
        None,
        &["[1] a"]
    )));
    ctx.loaded.task_list = false;
    let by = close(&mut ctx, MET, None, &["[1] a"]);
    assert_eq!((held(&by), bypasses(&by)), (false, 1));

    let p = only(NAMED);
    let mut ctx = turn(&p);
    for _ in 0..5 {
        assert!(held(&close(&mut ctx, MET, Some(&owed), &[])));
    }
    let ran = Skills {
        used: vec!["ponytail".into()],
        ..owed.clone()
    };
    assert!(!held(&close(&mut ctx, MET, Some(&ran), &[])));
    let waived = format!("{MET}\nSkill not used: ponytail — nothing to simplify");
    assert!(!held(&close(&mut ctx, &waived, Some(&owed), &[])));
    let gone = Skills {
        unavailable: vec!["ponytail".into()],
        ..owed
    };
    let by = close(&mut ctx, MET, Some(&gone), &[]);
    assert_eq!((held(&by), bypasses(&by)), (false, 1));
}

/// A subagent cannot consult, and may lack a tool. It is refused as often as
/// a rule that gives way, and only a sensitive commit is held for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_is_not_held_for_ever() {
    for (id, tries) in [
        (FIRST, 2),
        (DRIFT, 1),
        (IMPACT, 2),
        (ADVISOR, 2),
        (SPINE, 2),
    ] {
        let p = only(id);
        let mut ctx = turn(&p);
        ready(&p, &mut ctx, id).await;
        let (tool, input) = breaks(&p, id);
        for _ in 0..tries {
            let deny = call(&p, &mut ctx, tool, &input, true).await.deny.unwrap();
            assert!(!deny.contains("every time"), "{id}: {deny}");
        }
        let said = call(&p, &mut ctx, tool, &input, true).await;
        assert_eq!(said.deny, None, "{id}");
    }
    let p = only(REVIEW);
    let mut ctx = turn(&p);
    let (tool, input) = breaks(&p, REVIEW);
    for _ in 0..5 {
        assert!(call(&p, &mut ctx, tool, &input, true).await.deny.is_some());
    }
}

/// A turn without the `Skill` tool can run no skill at all.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_skill_tool_the_call_goes_by() {
    for id in [REVIEW, START] {
        let p = only(id);
        let mut ctx = turn(&p);
        ctx.loaded.skills = false;
        let told = goes_by(&p, &mut ctx, id).await;
        assert!(told.contains("no `Skill` tool"), "{id}: {told}");
    }
    let p = only(REVIEW);
    let mut ctx = turn(&p);
    ctx.loaded.skills = false;
    let (tool, input) = breaks(&p, REVIEW);
    let said = call(&p, &mut ctx, tool, &input, false).await;
    assert_eq!(unreviewed(&said.effects), ["security-audit", "pr-review"]);
}

/// The program ends a turn after 8 refusals in a row, so the last answer to
/// its question says whether the close was held.
#[test]
fn the_turn_knows_that_its_close_was_refused() {
    let p = only(SPINE);
    let mut ctx = turn(&p);
    assert!(!ctx.close_refused);
    close(&mut ctx, MET, None, &["[1] a"]);
    assert!(ctx.close_refused);
    close(&mut ctx, "Step 1 is still open.", None, &["[1] a"]);
    assert!(!ctx.close_refused);
}

#[test]
fn what_the_program_says_it_loaded() {
    let all = json!({"tools": ["Task", "Skill", "Read", "TodoWrite", "mcp__marvin-graph__graph_search"],
        "agents": [],
        "mcp_servers": [{"name": "marvin-graph", "status": "connected", "source": "sdk"}]});
    let with = |key: &str, value: Value| {
        let mut init = all.clone();
        init[key] = value;
        Loaded::read(&init)
    };
    let full = Loaded::default();
    assert_eq!(Loaded::read(&all), full);
    // What it does not say counts as there.
    assert_eq!(Loaded::read(&json!({})), full);
    assert_eq!(with("tools", json!([])), full);
    assert_eq!(with("agents", json!(["other"])), full);

    // Each status the program documents, with and without the server's tools.
    let bare = json!(["Task", "Skill", "Read", "TodoWrite"]);
    for (status, tools, none) in [
        ("connected", true, true),
        ("pending", true, false),
        ("failed", false, false),
        ("needs-auth", false, false),
        ("disabled", false, false),
        ("a new word", true, false),
    ] {
        let servers = json!([{"name": "marvin-graph", "status": status}]);
        assert_eq!(
            with("mcp_servers", servers.clone()).graph,
            tools,
            "{status}"
        );
        let init = json!({"tools": bare, "mcp_servers": servers});
        assert_eq!(Loaded::read(&init).graph, none, "{status}");
    }
    // A server that is not in the list has its tools or is not there.
    let other = json!([{"name": "other", "status": "connected"}]);
    assert_eq!(with("mcp_servers", other), full);

    let few = with("tools", json!(["Read"]));
    assert!(!few.advisor && !few.task_list && !few.skills);
}

/// The first message as a real program wrote it. A name that differs from it
/// would be read as something that is missing.
#[test]
fn the_first_message_of_a_real_program_is_read() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../claude-cli/tests/fixtures/");
    let init = |file: &str| -> Value {
        let text = std::fs::read_to_string(format!("{dir}{file}")).unwrap();
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|l| serde_json::from_str::<Value>(l["line"].as_str()?).ok())
            .find(|m| m["subtype"] == "init")
            .unwrap()
    };
    let full = Loaded::default();
    // Its one server, under the name of the graph's.
    let lab = init("sessions/rs-hookmcp.jsonl").to_string();
    assert!(lab.contains("mcp__lab__lab_echo"), "{lab}");
    let ours = lab
        .replace("mcp__lab__lab_echo", "mcp__marvin-graph__graph_search")
        .replace("\"name\":\"lab\"", "\"name\":\"marvin-graph\"");
    let mut ours: Value = serde_json::from_str(&ours).unwrap();
    assert_eq!(Loaded::read(&ours), full);
    ours["mcp_servers"][0]["status"] = "failed".into();
    assert_eq!(
        Loaded::read(&ours),
        Loaded {
            graph: false,
            ..full
        }
    );
    // Started without a server and without the switch for the task list.
    let bare = Loaded::read(&init("offline/ts-env.jsonl"));
    let want = Loaded {
        graph: false,
        task_list: false,
        ..full
    };
    assert_eq!(bare, want);
}

/// What the review rule says to try number `tries` of a commit of this file.
async fn review_refusal(file: &str, lines: usize, tries: usize) -> String {
    let p = only(REVIEW);
    p.git(&["reset", "-q", "--hard"]);
    p.write(file, &"x\n".repeat(lines));
    p.git(&["add", file]);
    let mut ctx = turn(&p);
    let (tool, input) = breaks(&p, REVIEW);
    let mut deny = String::new();
    for _ in 0..tries {
        let said = call(&p, &mut ctx, tool, &input, false).await;
        deny = said.deny.expect("a refusal");
    }
    assert!(deny.contains("stops every time"), "{deny}");
    deny
}

const BOUNDARY: &str = "This diff touches a security boundary";

#[tokio::test(flavor = "multi_thread")]
async fn a_sensitive_path_is_called_one() {
    let deny = review_refusal("src/auth/session.ts", 1, 1).await;
    assert!(deny.contains(BOUNDARY), "{deny}");
    assert!(deny.contains("src/auth/session.ts ("), "{deny}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_harmless_diff_is_called_large_and_nothing_else() {
    let deny = review_refusal("src/list.ts", 80, 1).await;
    assert!(deny.contains("1 file / 80 changed lines"), "{deny}");
    assert!(!deny.contains("boundary"), "{deny}");
}

#[tokio::test(flavor = "multi_thread")]
async fn past_the_cap_each_reason_stays_its_own() {
    let large = review_refusal("src/list.ts", 80, 3).await;
    assert!(!large.contains("boundary"), "{large}");
    let sensitive = review_refusal("src/auth/session.ts", 1, 3).await;
    assert!(sensitive.contains(BOUNDARY), "{sensitive}");
    assert!(
        sensitive.contains("does not lift by repetition"),
        "{sensitive}"
    );
}
