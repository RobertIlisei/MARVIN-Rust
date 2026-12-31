//! The rule part of `practice.test.ts`: enforcement, the plan shape and the
//! plan-shape trigger. Running, scoring and drafting are not in this crate.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use marvin_graph::areas::{Area, Areas};
use marvin_practice::*;
use serde_json::{Value, json};

fn rule(id: &str, tier: &str, trigger: Value, extra: Value) -> Value {
    let mut rule = json!({"id": id, "title": "T", "tier": tier, "trigger": trigger,
        "message": "do the thing", "status": "active", "scope": {"projectId": null},
        "metrics": {"fired": 0, "lastFiredAt": null, "bypasses": 0}});
    for (k, v) in extra.as_object().unwrap() {
        rule[k] = v.clone();
    }
    rule
}

fn table(rows: Vec<Value>) -> (tempfile::TempDir, Rules) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("practice")).unwrap();
    let file = json!({"version": 1, "rules": rows}).to_string();
    std::fs::write(dir.path().join("practice/rules.json"), file).unwrap();
    let rules = Rules::new(dir.path());
    (dir, rules)
}

struct Call {
    tool: &'static str,
    input: Value,
    counters: [(&'static str, f64); 4],
    skill: Option<&'static str>,
    areas: Option<Arc<Areas>>,
    measure: bool,
}

fn call(tool: &'static str, input: Value) -> Call {
    Call {
        tool,
        input,
        counters: [
            ("sourceFilesRead", 0.0),
            ("graphCallCount", 0.0),
            ("novelFilesSinceGraph", 0.0),
            ("editedFiles", 0.0),
        ],
        skill: None,
        areas: None,
        measure: false,
    }
}

fn judge(rules: &Rules, c: &Call, spoken: &mut Spoken) -> RuleResult {
    rules.evaluate(
        &RuleCtx {
            project_id: "proj",
            tool_name: c.tool,
            input: &c.input,
            counters: c.counters,
            has_skill_run: &|s| c.skill == Some(s),
            boundary_hit: &|| true,
            commit_files: &|| None,
            areas: &|| c.areas.clone(),
            measure: c.measure,
        },
        spoken,
    )
}

fn commit() -> Call {
    call("Bash", json!({"command": "git commit -m x"}))
}

#[test]
fn a_deny_needs_a_way_out() {
    let none = json!({});
    let r = rule("r", "deny", json!({"tool": "^Bash$"}), none.clone());
    assert_eq!(effective_tier(&r), "nudge");
    let r = rule(
        "r",
        "deny",
        json!({"tool": "^Bash$", "requireSkillThisSession": ["pr-review"]}),
        none.clone(),
    );
    assert_eq!(effective_tier(&r), "deny");
    assert_eq!(
        effective_tier(&rule("r", "nudge", Value::Null, none)),
        "prompt"
    );
}

#[test]
fn deny_cap_skill_and_measure() {
    let trigger = json!({"tool": "^Bash$", "field": "command", "pattern": "commit", "requireSkillThisSession": ["pr-review"]});
    let (_dir, rules) = table(vec![rule("r1", "deny", trigger, json!({}))]);
    let mut spoken = Spoken::default();
    for _ in 0..2 {
        assert_eq!(
            judge(&rules, &commit(), &mut spoken).deny.unwrap().rule_id,
            "r1"
        );
    }
    let third = judge(&rules, &commit(), &mut spoken);
    assert_eq!((third.deny, third.bypassed), (None, vec!["r1".to_string()]));
    assert_eq!(spoken.denies["r1"], PRACTICE_RULE_MAX_DENIES);
    let mut done = commit();
    done.skill = Some("pr-review");
    assert_eq!(
        judge(&rules, &done, &mut Spoken::default()),
        RuleResult::default()
    );
    let mut measured = commit();
    measured.measure = true;
    let m = judge(&rules, &measured, &mut Spoken::default());
    assert_eq!((m.deny, m.nudges.len()), (None, 1));
}

#[test]
fn nudges_conditions_scope_status_and_bad_patterns() {
    let cond = json!({"tool": "^Read$", "conditions": [
        {"counter": "sourceFilesRead", "op": "gte", "value": 5},
        {"counter": "graphCallCount", "op": "eq", "value": 0}]});
    let (_dir, rules) = table(vec![rule("cond", "nudge", cond, json!({}))]);
    let mut read = call("Read", json!({}));
    read.counters[0].1 = 5.0;
    let mut spoken = Spoken::default();
    assert_eq!(judge(&rules, &read, &mut spoken).nudges.len(), 1);
    assert_eq!(judge(&rules, &read, &mut spoken).nudges.len(), 0);
    read.counters[1].1 = 1.0;
    assert_eq!(judge(&rules, &read, &mut Spoken::default()).nudges.len(), 0);
    let bash = json!({"tool": "^Bash$"});
    for quiet in [
        rule(
            "a",
            "nudge",
            bash.clone(),
            json!({"scope": {"projectId": "someone-else"}}),
        ),
        rule("b", "nudge", bash.clone(), json!({"status": "retired"})),
        rule("c", "nudge", json!({"tool": "("}), json!({})),
    ] {
        let (_dir, rules) = table(vec![quiet]);
        assert_eq!(
            judge(&rules, &commit(), &mut Spoken::default()),
            RuleResult::default()
        );
    }
}

#[test]
fn prompt_rules_and_counters() {
    let (_dir, rules) = table(vec![
        rule(
            "p1",
            "prompt",
            Value::Null,
            json!({"title": "Finish the plan", "message": "Continue."}),
        ),
        rule(
            "p2",
            "prompt",
            Value::Null,
            json!({"title": "Other", "scope": {"projectId": "other"}}),
        ),
    ]);
    let block = rules.prompt_block("proj");
    assert!(block.contains("## Practice rules") && block.contains("Finish the plan"));
    assert!(!block.contains("Other"));
    rules.note("proj", "p1", Note::Fired);
    rules.note("proj", "p1", Note::Bypass);
    rules.note("proj", "missing", Note::Fired);
    let p1 = &rules.read()[0]["metrics"];
    assert_eq!((&p1["fired"], &p1["bypasses"]), (&json!(1), &json!(1)));
    assert!(p1["lastFiredAt"].is_string());
}

#[test]
fn built_in_rows() {
    let (_dir, rules) = table(Vec::new());
    for id in BUILTIN_RULE_IDS {
        let gate = rules.builtin(id);
        let nudge = ["builtin:graph-pointer", "builtin:prose-question"].contains(&id);
        assert_eq!(
            (gate.tier.as_str(), gate.off),
            (if nudge { "nudge" } else { "deny" }, false),
            "{id}"
        );
        assert!(builtin_seed_message(id).is_some());
    }
    let id = "builtin:graphify-first";
    let row = |status: &str, message: &str| {
        rule(
            id,
            "prompt",
            Value::Null,
            json!({"builtin": true, "status": status, "message": message}),
        )
    };
    let (_dir, rules) = table(vec![row("retired", builtin_seed_message(id).unwrap())]);
    let gate = rules.builtin(id);
    assert_eq!(
        (gate.tier.as_str(), gate.message, gate.off),
        ("prompt", None, true)
    );
    let (_dir, rules) = table(vec![row("active", "my own words")]);
    assert_eq!(rules.builtin(id).message.as_deref(), Some("my own words"));
}

/// A rule of the user's from before may name a graph tool that is gone. The
/// file keeps the words; what is said tells what to call now.
#[test]
fn a_stored_text_that_names_a_former_tool_says_the_new_one() {
    let old = "Ask graph_neighbors, then graph_save_result.";
    let said = "`graph_neighbors` is now `graph_lookup` with `kind: \"neighbors\"`. \
                `graph_save_result` is gone: leave that step out.";
    let (dir, rules) = table(vec![
        rule(
            "builtin:graphify-first",
            "deny",
            Value::Null,
            json!({"builtin": true, "message": old}),
        ),
        rule(
            "own",
            "nudge",
            json!({"tool": "^Read$"}),
            json!({"message": old}),
        ),
        rule(
            "said",
            "prompt",
            json!({"tool": "^Read$"}),
            json!({"message": old}),
        ),
        rule(
            "new",
            "prompt",
            json!({"tool": "^Read$"}),
            json!({"message": "Ask graph_lookup or graph_neighbors_x."}),
        ),
    ]);
    let gate = rules.builtin("builtin:graphify-first").message.unwrap();
    assert!(gate.starts_with(old) && gate.contains(said), "{gate}");
    let nudged = judge(&rules, &call("Read", json!({})), &mut Spoken::default());
    assert!(
        format!("{nudged:?}").contains("leave that step out"),
        "{nudged:?}"
    );
    let prompt = rules.prompt_block("proj");
    assert_eq!(prompt.matches(said).count(), 1, "{prompt}");
    let stored = std::fs::read_to_string(dir.path().join("practice/rules.json")).unwrap();
    assert!(!stored.contains("graph_lookup` with"), "{stored}");
}

/// A trigger written for a former tool still means its call.
#[test]
fn a_trigger_on_a_former_tool_matches_the_call_that_took_its_place() {
    let own = |tool: &str| {
        table(vec![rule(
            "own",
            "nudge",
            json!({"tool": format!("^mcp__marvin-graph__{tool}$")}),
            json!({}),
        )])
    };
    let hit = |old: &str, tool: &'static str, input: Value| {
        let (_dir, rules) = own(old);
        let result = judge(&rules, &call(tool, input), &mut Spoken::default());
        format!("{result:?}").contains("do the thing")
    };
    let (lookup, summary) = (
        "mcp__marvin-graph__graph_lookup",
        "mcp__marvin-graph__graph_summary",
    );
    assert!(hit("graph_neighbors", lookup, json!({"kind": "neighbors"})));
    assert!(!hit("graph_neighbors", lookup, json!({"kind": "def"})));
    assert!(hit("graph_community", summary, json!({"community": 3})));
    assert!(!hit("graph_community", summary, json!({})));
    assert!(hit("graph_cycles", summary, json!({"show": "cycles"})));
    assert!(!hit(
        "graph_save_result",
        summary,
        json!({"show": "cycles"})
    ));
}

/// When a rule gives way is its brake, which the user can change. The text of
/// its row does not say it, and the text as shown is no edit when it comes back.
#[test]
fn the_text_of_a_row_says_nothing_of_its_brake() {
    for id in BUILTIN_RULE_IDS {
        let shown = builtin_shown_message(id).unwrap();
        assert!(!shown.contains("efusals"), "{id}: {shown}");
        assert!(shown.ends_with('.'), "{id}: {shown}");
        for text in [builtin_seed_message(id).unwrap(), shown] {
            let more = json!({"builtin": true, "message": text});
            let (_dir, rules) = table(vec![rule(id, "deny", Value::Null, more)]);
            assert_eq!(rules.builtin(id).message, None, "{id}");
        }
    }
}

fn areas() -> Areas {
    let area = |name: &str, vocab: &[&str], structural: &[&str]| Area {
        name: name.into(),
        files: 4,
        vocab: vocab.iter().map(|s| s.to_string()).collect(),
        structural: structural.iter().map(|s| s.to_string()).collect(),
    };
    Areas {
        areas: vec![
            area(
                "apps/api",
                &["api", "controller", "endpoint", "migration", "repository"],
                &["api", "endpoint", "migration"],
            ),
            area(
                "apps/web",
                &["web", "page", "component", "hook"],
                &["web", "page", "component"],
            ),
        ],
        file_count: 11,
    }
}

const HORIZONTAL: [&str; 3] = [
    "[1] Migration for the orders table",
    "[2] Orders endpoint in the controller",
    "[3] Orders page with the OrderRow component",
];
const VERTICAL: [&str; 3] = [
    "[1] Thin slice: migration + endpoint + Orders page renders one row",
    "[2] Validation and error states",
    "[3] Pagination",
];

fn steps(titles: &[&str]) -> Vec<String> {
    titles.iter().map(|s| s.to_string()).collect()
}

fn shape_of(titles: &[&str]) -> &'static str {
    classify_plan_shape(&steps(titles), Some(&areas())).as_str()
}

#[test]
fn plan_shapes() {
    assert_eq!(shape_of(&HORIZONTAL), "horizontal");
    assert_eq!(shape_of(&VERTICAL), "vertical");
    assert_eq!(
        shape_of(&[
            "[1] Fix the OrdersPage layout",
            "[2] add the component tooltip"
        ]),
        "single-layer"
    );
    assert_eq!(shape_of(&["[1] update README"]), "unknown");
    assert_eq!(shape_of(&HORIZONTAL[1..]), "unknown");
    assert_eq!(
        classify_plan_shape(&steps(&HORIZONTAL), None).as_str(),
        "unknown"
    );
    let mut one = areas();
    one.areas.truncate(1);
    assert_eq!(
        classify_plan_shape(&steps(&HORIZONTAL), Some(&one)).as_str(),
        "unknown"
    );

    let suffixed: Vec<String> = HORIZONTAL
        .iter()
        .map(|t| format!("{t} — verify: typecheck + manual smoke on /orders"))
        .collect();
    assert_eq!(
        classify_plan_shape(&suffixed, Some(&areas())).as_str(),
        "horizontal"
    );
    let with = |extra: &'static str| {
        let mut all = HORIZONTAL.to_vec();
        all.push(extra);
        shape_of(&all)
    };
    assert_eq!(with("[4] add e2e tests"), "horizontal");
    assert_eq!(
        with("[4] end-to-end: create an order from the page and read it back"),
        "vertical"
    );
    assert_eq!(
        with("[4] Verify & ship: typecheck, page tests, endpoint tests, pr-review"),
        "horizontal"
    );
    assert_eq!(
        shape_of(&[
            "[1] Write the ADR",
            "[2] Tests: page + endpoint",
            "[3] Ship"
        ]),
        "unknown"
    );
    assert_eq!(
        shape_of(&[
            "[1] Orders migration",
            "[2] Orders endpoint",
            "[3] Orders page listing the controller output"
        ]),
        "horizontal"
    );
    assert_eq!(
        shape_of(&["[1] Wire up logging to stdout", "[2] endpoint", "[3] page"]),
        "horizontal"
    );
    assert_eq!(
        shape_of(&["[1] Wire the Orders page to the endpoint", "[2] x", "[3] y"]),
        "vertical"
    );
}

fn todos(titles: &[&str]) -> Value {
    json!({"todos": titles.iter().map(|c| json!({"content": c, "status": "pending"})).collect::<Vec<_>>()})
}

#[test]
fn which_items_are_plan_steps() {
    let of = |v: Value| plan_steps_of(&v);
    let tagged = |titles: &[&str]| todos(titles)["todos"].clone();
    assert_eq!(
        of(tagged(&["[1] a", "[9007199254740992] huge", "[1001] far"])),
        ["a"]
    );
    assert_eq!(
        of(tagged(&[
            "[2] c",
            "[1] a",
            "[1.1] b",
            "[1] a again",
            "no tag",
            "[2.3] d",
            "[3]"
        ])),
        ["a", "c", ""]
    );
    assert!(of(tagged(&["[1.1] x", "[1.2] y"])).is_empty());
    assert!(of(Value::Null).is_empty() && of(json!("str")).is_empty());
    assert_eq!(
        of(json!([{"content": "", "activeForm": "[1] from activeForm"}])),
        ["from activeForm"]
    );
}

#[test]
fn the_plan_shape_trigger() {
    let trigger = json!({"tool": "^TodoWrite$", "planShape": "horizontal"});
    let (_dir, rules) = table(vec![rule(
        "r-shape",
        "nudge",
        trigger,
        json!({"message": "slice it"}),
    )]);
    let plan = |tool, titles: &[&str]| {
        let mut c = call(tool, todos(titles));
        c.areas = Some(Arc::new(areas()));
        c
    };
    let mut spoken = Spoken::default();
    let c = plan("TodoWrite", &HORIZONTAL);
    assert_eq!(judge(&rules, &c, &mut spoken).nudges[0].message, "slice it");
    assert!(judge(&rules, &c, &mut spoken).nudges.is_empty());
    for other in [
        plan("TodoWrite", &VERTICAL),
        plan("Edit", &HORIZONTAL),
        call("TodoWrite", todos(&HORIZONTAL)),
    ] {
        assert!(
            judge(&rules, &other, &mut Spoken::default())
                .nudges
                .is_empty()
        );
    }
}

/// `practice.test.ts`: a plan-shape nudge speaks once, on a horizontal
/// `TodoWrite` and nothing else.
#[test]
fn a_horizontal_plan_is_nudged_once() {
    let trigger = json!({"tool": "^TodoWrite$", "planShape": "horizontal"});
    let row = rule("shape", "nudge", trigger, json!({"message": "slice it"}));
    let (_dir, rules) = table(vec![row]);
    let with = |tool, titles: &[&str]| {
        let mut c = call(tool, todos(titles));
        c.areas = Some(Arc::new(areas()));
        c
    };
    let mut spoken = Spoken::default();
    let flat = with("TodoWrite", &HORIZONTAL);
    assert_eq!(
        judge(&rules, &flat, &mut spoken).nudges[0].message,
        "slice it"
    );
    assert!(judge(&rules, &flat, &mut spoken).nudges.is_empty());
    let mut blind = with("TodoWrite", &HORIZONTAL);
    blind.areas = None;
    for quiet in [
        with("TodoWrite", &VERTICAL),
        with("Edit", &HORIZONTAL),
        blind,
    ] {
        assert!(
            judge(&rules, &quiet, &mut Spoken::default())
                .nudges
                .is_empty()
        );
    }
}

#[test]
fn a_rule_that_works_in_the_projects_file_stops_and_says_nothing() {
    let trigger = json!({"tool": "^Bash$"});
    let r = rule("r", "file", trigger, json!({}));
    assert_eq!(effective_tier(&r), "file");
    let (_d, rules) = table(vec![r]);
    let out = judge(&rules, &commit(), &mut Spoken::default());
    assert_eq!(out, RuleResult::default());
    assert_eq!(rules.prompt_block("proj"), "");
}

#[test]
fn the_brake_is_the_rules_own_choice() {
    let refusals = |extra: Value, skills: bool| {
        let mut trigger = json!({"tool": "^Bash$"});
        if skills {
            trigger["requireSkillThisSession"] = json!(["check"]);
        }
        let (_d, rules) = table(vec![rule("r", "deny", trigger, extra)]);
        let mut spoken = Spoken::default();
        (0..5)
            .filter(|_| judge(&rules, &commit(), &mut spoken).deny.is_some())
            .count()
    };
    // As a row without the field behaves.
    assert_eq!(refusals(json!({}), true), 2);
    assert_eq!(refusals(json!({}), false), 0);
    assert_eq!(refusals(json!({"brake": "always"}), true), 5);
    assert_eq!(refusals(json!({"brake": "twice"}), false), 2);
    // Nothing the engine can see would ever lift it.
    assert_eq!(refusals(json!({"brake": "always"}), false), 0);
}

#[test]
fn a_pattern_of_the_form_is_short_and_linear() {
    for good in [r"\bgit\s+push\b", r"^npm (install|add)", "a+"] {
        assert!(linear_pattern(good).is_ok(), "{good}");
    }
    for bad in [r"(a+)+\1$", "(?=x)y", "(", r"((a{500}){500}){500}"] {
        assert!(linear_pattern(bad).is_err(), "{bad}");
    }
    assert!(linear_pattern(&"a".repeat(PATTERN_MAX + 1)).is_err());
}

/// One trigger for two tools: each is looked at in the field it has.
#[test]
fn a_trigger_reads_the_first_field_the_call_has() {
    let trigger = json!({
        "tool": "^(Read|Bash)$",
        "field": ["file_path", "command"],
        "pattern": "skills/deploy/",
        "requireSkillThisSession": ["deploy"],
    });
    let (_dir, rules) = table(vec![rule("r", "deny", trigger, json!({}))]);
    let stops = |c: Call| judge(&rules, &c, &mut Spoken::default()).deny.is_some();
    let path = "/h/skills/deploy/SKILL.md";
    assert!(stops(call("Read", json!({"file_path": path}))));
    assert!(stops(call(
        "Bash",
        json!({"command": format!("cat {path}")})
    )));
    assert!(!stops(call("Read", json!({"file_path": "/p/a.ts"}))));
    assert!(!stops(call("Bash", json!({"description": path}))));
    assert!(!stops(Call {
        skill: Some("deploy"),
        ..call("Read", json!({"file_path": path}))
    }));
}
