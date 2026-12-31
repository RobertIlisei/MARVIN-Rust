//! `turn-close-hook.test.ts`, `workflow-guard.test.ts` and
//! `go-ahead-close.test.ts`. `hasScopeMet` is `marvin-sessions`' and tested there.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::{Value, json};

const MET: &str = "All done.\n\n**Scope met:** shipped. Anything else, or should I stop?\n<!-- marvin:scope-met -->";
const ASK: &str = "Shall I go ahead with step 1?";

fn facts(mutations: u32) -> TurnFacts {
    TurnFacts {
        mutations,
        mode: "agent".into(),
        ..TurnFacts::default()
    }
}

fn todos() -> Value {
    json!([
        {"content": "[1] write the migration", "status": "completed"},
        {"content": "[2] run it on staging", "status": "in_progress"},
        {"content": "[3] update the runbook", "status": "pending"},
    ])
}

fn kind(text: &str, facts: &TurnFacts, fired: bool) -> Option<CloseKind> {
    decide_turn_close(text, facts, fired).map(|d| d.kind)
}

#[test]
fn which_closes_are_refused() {
    let d = decide_turn_close("Done, files updated.", &facts(3), false).unwrap();
    assert_eq!(d.kind, CloseKind::ScopeMetMissing);
    assert!(d.reason.contains("3 edits") && d.reason.contains("marvin:scope-met"));
    for text in [
        "**Scope met:** done.\n<!-- marvin:scope-met -->",
        "Want me to commit?",
        "**Not scope met — verification is still running.** Two steps remain.",
        "Once that's pushed I'll pick it up.",
        "Polling the pipeline now.",
    ] {
        assert_eq!(kind(text, &facts(2), false), None, "{text}");
    }
    let open = TurnFacts {
        last_todos: Some(todos()),
        ..facts(0)
    };
    let d = decide_turn_close("Migration written.", &open, false).unwrap();
    assert_eq!(d.kind, CloseKind::PlanStepsOpen);
    assert!(d.reason.contains("2 steps") && d.reason.contains("run it on staging"));
    assert_eq!(kind("Migration written.", &open, true), None);
    let machine = TurnFacts {
        machine_turn: true,
        ..open.clone()
    };
    assert_eq!(kind("Migration written.", &machine, false), None);
    assert_eq!(kind("", &open, false), None);
    let done = TurnFacts {
        last_todos: Some(json!([{"content": "x", "status": "completed"}])),
        ..facts(0)
    };
    assert_eq!(kind("All done.", &done, false), None);
    let both = TurnFacts {
        mutations: 1,
        ..open
    };
    assert_eq!(
        kind("Edited.", &both, false),
        Some(CloseKind::ScopeMetMissing)
    );
}

#[test]
fn a_stale_plan() {
    let met = "**Scope met:** done.\n<!-- marvin:scope-met -->";
    let stale = TurnFacts {
        plan_open_steps: vec!["[2] run it on staging".into()],
        ..facts(3)
    };
    let d = decide_turn_close(met, &stale, false).unwrap();
    assert_eq!(d.kind, CloseKind::PlanStale);
    assert!(d.reason.contains("run it on staging"));
    for other in [
        TurnFacts {
            last_todos: Some(json!([])),
            ..stale.clone()
        },
        TurnFacts {
            mutations: 2,
            ..stale.clone()
        },
        TurnFacts {
            plan_open_steps: Vec::new(),
            ..stale.clone()
        },
    ] {
        assert_eq!(kind(met, &other, false), None);
    }
    assert_eq!(
        kind("Edited.", &stale, false),
        Some(CloseKind::ScopeMetMissing)
    );
}

fn stop(ctx: &mut DesignCtx, text: &str, active: bool, turn: &TurnFacts) -> PreAnswer {
    let close = CloseFacts {
        last_message: text,
        stop_hook_active: active,
        turn: turn.clone(),
        backlog: None,
        skills: None,
    };
    turn_close(ctx, &close)
}

fn blocked(a: &PreAnswer) -> bool {
    a.output["decision"] == "block"
}

#[test]
fn the_stop_hook_blocks_once_and_its_modes() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let first = stop(&mut ctx, "Done.", false, &facts(2));
    assert!(blocked(&first));
    assert!(
        first.output["reason"]
            .as_str()
            .unwrap()
            .contains("Scope met")
    );
    assert_eq!(stop(&mut ctx, "Done.", false, &facts(2)).output, json!({}));
    assert_eq!(
        stop(&mut p.ctx(), "Done.", true, &facts(2)).output,
        json!({})
    );
    let mut measure = DesignCtx::new(TurnSetup {
        mode: Mode::Measure,
        ..p.setup()
    });
    let said = stop(&mut measure, "Done.", false, &facts(1));
    assert_eq!(said.output, json!({}));
    assert_eq!(kinds(&said.effects), ["turn.close.measured"]);
    let mut off = DesignCtx::new(TurnSetup {
        mode: Mode::Off,
        ..p.setup()
    });
    let said = stop(&mut off, "Done.", false, &facts(1));
    assert_eq!((said.output, said.effects.len()), (json!({}), 0));
}

fn brief(id: &str, title: &str) -> Brief {
    Brief {
        id: id.into(),
        title: title.into(),
    }
}

#[test]
fn the_backlog_at_the_close() {
    let claimed = BacklogFacts {
        claimed: vec![brief("fix-the-fx-date", "Fix the FX date")],
        related: Vec::new(),
    };
    let d = decide_backlog_close(MET, &claimed).unwrap();
    assert_eq!(d.kind, CloseKind::BacklogClaimedOpen);
    assert!(d.reason.contains("fix-the-fx-date") && d.reason.contains("backlog_resolve"));
    assert_eq!(
        decide_backlog_close("Still working; the gate is running.", &claimed),
        None
    );
    assert_eq!(decide_backlog_close(MET, &BacklogFacts::default()), None);
    let related = BacklogFacts {
        claimed: Vec::new(),
        related: vec![brief("invoice-fx-anchor", "Invoice FX anchor")],
    };
    let d = decide_backlog_close(MET, &related).unwrap();
    assert_eq!(d.kind, CloseKind::BacklogRelated);
    assert!(d.reason.contains("invoice-fx-anchor"));
    let lower = d.reason.to_lowercase();
    assert!(
        lower.contains("only if") || lower.contains("otherwise leave"),
        "{lower}"
    );
}

#[test]
fn which_items_are_candidates() {
    let p = Project::new();
    let item = |id: &str, status: &str, by: &str, body: &str| {
        let claim = if by.is_empty() {
            String::new()
        } else {
            format!("claimedBy: {by}\n")
        };
        p.write(
            &format!(".marvin/backlog/{id}.md"),
            &format!(
                "---\ntitle: {id}\nstatus: {status}\nseverity: medium\n{claim}---\n\n{body}\n"
            ),
        );
    };
    item("mine", "doing", "sess-1", "");
    // A pulled tab can only propose, and did.
    let proposed = "sess-1\nproposed: done 2026-05-01: all of it";
    item("said-to-be-done", "doing", proposed, "");
    item(
        "someone-elses",
        "doing",
        "sess-2",
        "see apps/api/src/InvoiceService.java",
    );
    item(
        "names-my-file",
        "open",
        "",
        "the rate is read in apps/api/src/InvoiceService.java:120",
    );
    item(
        "names-another-file",
        "open",
        "",
        "see apps/web/src/Other.tsx",
    );
    item(
        "done-already",
        "done",
        "",
        "apps/api/src/InvoiceService.java",
    );
    let items = marvin_notes::backlog::list_backlog(&p.root, None);
    let edited = ["/proj/wt/apps/api/src/InvoiceService.java".to_string()];
    let c = backlog_close_candidates(&items, "sess-1", &edited);
    let ids = |v: &[Brief]| v.iter().map(|b| b.id.clone()).collect::<Vec<_>>();
    assert_eq!(
        (ids(&c.claimed), ids(&c.related)),
        (vec!["mine".into()], vec!["names-my-file".into()])
    );
}

#[test]
fn claimed_items_block_twice_even_on_a_machine_turn() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let read = || {
        Some(BacklogFacts {
            claimed: vec![brief("mine", "Mine")],
            related: Vec::new(),
        })
    };
    let close = CloseFacts {
        last_message: MET,
        stop_hook_active: false,
        turn: TurnFacts {
            machine_turn: true,
            ..facts(1)
        },
        backlog: Some(&read),
        skills: None,
    };
    assert!(blocked(&turn_close(&mut ctx, &close)));
    assert!(blocked(&turn_close(&mut ctx, &close)));
    assert_eq!(turn_close(&mut ctx, &close).output, json!({}));
}

fn go_facts() -> TurnFacts {
    TurnFacts {
        seeded_open: vec!["[1] write the migration".into(), "[2] run it".into()],
        seeded_step_count: 2.0,
        ..facts(0)
    }
}

#[test]
fn a_go_ahead_question_over_a_seeded_plan() {
    let base = go_facts();
    let d =
        decide_go_ahead_close(&format!("I read the brief. Two steps.\n\n{ASK}"), &base).unwrap();
    assert_eq!(d.kind, CloseKind::GoAhead);
    assert!(d.reason.contains("[1] write the migration") && d.reason.contains("stay open"));
    let machine = TurnFacts {
        machine_turn: true,
        ..base.clone()
    };
    assert!(decide_go_ahead_close(ASK, &machine).is_some());
    for other in [
        TurnFacts {
            mode: "plan".into(),
            ..base.clone()
        },
        TurnFacts {
            mode: "ask".into(),
            ..base.clone()
        },
        TurnFacts {
            seeded_open: Vec::new(),
            seeded_step_count: 0.0,
            ..base.clone()
        },
        TurnFacts {
            asked_user_question: true,
            ..base.clone()
        },
    ] {
        assert_eq!(decide_go_ahead_close(ASK, &other), None);
    }
    for text in [
        "Shall I start with step 1, or do step 3 first?".to_string(),
        "Which database should the migration target?".into(),
        format!("{ASK} Or is the schema wrong?"),
        "Done with step 1. Shall I go ahead with step 2? And should I update the docs?".into(),
    ] {
        assert_eq!(decide_go_ahead_close(&text, &base), None, "{text}");
    }
    let with = |items: &[&str]| TurnFacts {
        last_todos: Some(
            items
                .iter()
                .map(|c| json!({"content": c, "status": "pending"}))
                .collect(),
        ),
        ..base.clone()
    };
    assert!(
        decide_go_ahead_close(ASK, &with(&["[1] write the migration", "[2] run it"])).is_some()
    );
    for bad in [
        ["[1] write the migration", "also tidy the logs"],
        ["[1] write the migration", "[7] a step nobody seeded"],
    ] {
        assert_eq!(decide_go_ahead_close(ASK, &with(&bad)), None);
    }
}

#[test]
fn the_go_ahead_rule_stops_once_a_turn() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let said = stop(&mut ctx, ASK, false, &go_facts());
    assert!(blocked(&said));
    assert_eq!(kinds(&said.effects), ["plan.goahead.block"]);
    assert_eq!(stop(&mut ctx, ASK, false, &go_facts()).output, json!({}));

    // A row whose message is the seed's keeps the rule's own words.
    let seed = marvin_practice::builtin_seed_message("builtin:go-ahead");
    p.rows(vec![row(
        "builtin:go-ahead",
        "deny",
        json!({"builtin": true, "message": seed}),
    )]);
    let mut ctx = p.ctx();
    assert_eq!(stop(&mut ctx, ASK, true, &go_facts()).output, json!({}));
    let first = stop(&mut ctx, ASK, false, &go_facts());
    assert!(blocked(&first));
    assert!(
        first.output["reason"]
            .as_str()
            .unwrap()
            .contains("ADR-0067")
    );
    assert_eq!(stop(&mut ctx, ASK, false, &go_facts()).output, json!({}));
    let mut measure = DesignCtx::new(TurnSetup {
        mode: Mode::Measure,
        ..p.setup()
    });
    assert_eq!(
        stop(&mut measure, ASK, false, &go_facts()).output,
        json!({})
    );
    p.rows(vec![row(
        "builtin:go-ahead",
        "deny",
        json!({"builtin": true, "status": "retired"}),
    )]);
    assert_eq!(
        stop(&mut p.ctx(), ASK, false, &go_facts()).output,
        json!({})
    );
}

#[test]
fn open_work() {
    let list = json!([
        {"content": "Write the loader", "status": "completed"},
        {"content": "Wire the API", "status": "in_progress"},
        {"content": "Add tests", "status": "pending"},
    ]);
    assert_eq!(open_todos(&list), ["Wire the API", "Add tests"]);
    for none in [
        json!([{"content": "x", "status": "completed"}]),
        Value::Null,
        json!("not an array"),
    ] {
        assert!(open_todos(&none).is_empty());
    }
    let active = json!([{"activeForm": "Wiring the API", "status": "in_progress"}]);
    assert_eq!(open_todos(&active), ["Wiring the API"]);
    let state = json!({"activePlanId": "b", "plans": [
        {"id": "a", "steps": [{"content": "old step", "status": "pending"}]},
        {"id": "b", "steps": [{"content": "Build loader", "status": "completed"},
            {"content": "Wire API", "status": "in_progress"}, {"content": "Write tests", "status": "pending"}]},
    ]});
    assert_eq!(open_plan_steps(&state), ["Wire API", "Write tests"]);
    let lonely =
        json!({"plans": [{"id": "p", "steps": [{"content": "lonely", "status": "pending"}]}]});
    assert_eq!(open_plan_steps(&lonely), ["lonely"]);
    for none in [
        json!({"activePlanId": "p", "plans": [{"id": "p", "steps": [{"content": "x", "status": "completed"}]}]}),
        Value::Null,
        json!({}),
        json!({"plans": "nope"}),
        json!({"plans": [{"steps": "nope"}]}),
        json!("garbage"),
    ] {
        assert!(open_plan_steps(&none).is_empty(), "{none}");
    }
}

#[test]
fn a_scope_of_done_nobody_ticked() {
    let with = |b: &str| format!("# ADR-0099\n\n## Context\nblah\n\n## Scope of Done\n{b}\n");
    assert!(scope_of_done_entirely_unticked(&with(
        "- [ ] wire it\n- [ ] test it"
    )));
    assert!(!scope_of_done_entirely_unticked(&with(
        "- [x] wire it\n- [ ] migrate later"
    )));
    assert!(!scope_of_done_entirely_unticked(&with(
        "- [x] wire it\n- [x] test it"
    )));
    assert!(!scope_of_done_entirely_unticked(
        "# ADR\n## Decision\ndid stuff"
    ));
    assert!(!scope_of_done_entirely_unticked(
        "## Scope of Done\n- [x] done it\n\n## Consequences\n- [ ] prose"
    ));
    // The whole section is read, to the next heading.
    assert!(!scope_of_done_entirely_unticked(&with("- [ ] a\n- [x] b")));
    assert!(scope_of_done_entirely_unticked(&with("\n- [ ] a")));
}

fn gap() -> WorkflowGap {
    WorkflowGap::default()
}

fn own(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_reconcile_prompt() {
    assert!(!has_workflow_gap(&gap()));
    let g = WorkflowGap {
        open_todos: own(&["Add tests"]),
        unticked_adrs: own(&["0099-something.md"]),
        ..gap()
    };
    let (reason, prompt) = build_reconcile_prompt(&g);
    assert!(reason.contains("ADR-0057") && !reason.contains("ADR-0100"));
    assert!(prompt.contains("Add tests") && prompt.contains("0099-something.md"));
    let lower = prompt.to_lowercase();
    assert!(lower.contains("do not mark or tick anything merely to clear"));
    assert!(!prompt.contains("backlog_add") && !prompt.contains("no `[N]` step tags"));
    let conditions = WorkflowGap {
        open_conditions: own(&["Add a rollback path", "Confirm the index exists"]),
        ..gap()
    };
    assert!(has_workflow_gap(&conditions));
    let (reason, prompt) = build_reconcile_prompt(&conditions);
    assert!(reason.contains("ADR-0100"));
    for part in [
        "Add a rollback path",
        "Confirm the index exists",
        "`met`",
        "`not met`",
        "waived",
        "backlog_add",
        "needs no backlog item",
    ] {
        assert!(prompt.contains(part), "{part}");
    }
    let untagged = WorkflowGap {
        open_todos: own(&["Test-connection endpoint"]),
        untagged_close: true,
        ..gap()
    };
    let (_, prompt) = build_reconcile_prompt(&untagged);
    assert!(prompt.contains("no `[N]` step tags") && prompt.contains(".marvin/plans/"));
}

#[test]
fn open_items_of_both_sides() {
    assert_eq!(
        merge_open_items(
            &own(&["Operator endpoints", "Verify M2"]),
            &own(&["verify m2", "Park the items"])
        ),
        ["Operator endpoints", "Verify M2", "Park the items"]
    );
    assert_eq!(merge_open_items(&own(&["One"]), &[]), ["One"]);
    assert_eq!(merge_open_items(&[], &own(&["Two"])), ["Two"]);
    assert!(merge_open_items(&own(&["", "   "]), &[]).is_empty());
    let many: Vec<String> = (0..30).map(|i| format!("s{i}")).collect();
    assert_eq!(merge_open_items(&many, &[]).len(), 20);
}

#[test]
fn consequences_of_the_own_change() {
    let item = |id: &str, title: &str, body: &str| ParkedItem {
        id: id.into(),
        title: title.into(),
        body: body.into(),
    };
    let files = own(&[
        "apps/api/src/main/java/com/example/shop/document/DocumentType.java",
        "apps/api/src/main/java/com/example/shop/document/DocumentService.java",
        "docs/adr/0901-document-access-and-retention.md",
    ]);
    let openapi = item(
        "teach-the-enum",
        "Teach the document OpenAPI enum PROOF_OF_SUBMISSION",
        "ADR-0901 D3 added DocumentType PROOF_OF_SUBMISSION.",
    );
    let unrelated = item("upgrade", "Upgrade chart-lib", "Plain dependency upgrade.");
    let hits = own_change_consequences(&[openapi.clone(), unrelated], &files, None);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "teach-the-enum");
    assert!(["ADR-0901", "DocumentType"].contains(&hits[0].because.as_str()));
    let adr = own_change_consequences(std::slice::from_ref(&openapi), &files[2..], None);
    assert_eq!(adr[0].because, "ADR-0901");
    let restore = item(
        "dr",
        "DR restore test",
        "(branch marvin/tab/docs-and-infrastructure-cleanup) storage.toml reads it",
    );
    let by_file = own_change_consequences(
        std::slice::from_ref(&restore),
        &own(&["infrastructure/storage/storage.toml"]),
        None,
    );
    assert_eq!(by_file[0].because, "storage.toml");
    let branch = "marvin/tab/docs-and-infrastructure-cleanup";
    let by_branch =
        own_change_consequences(&[restore], &own(&["docs/runbooks/x.md"]), Some(branch));
    assert_eq!(by_branch[0].because, branch);
    let longer = item(
        "x",
        "x",
        "DocumentServiceFactory and index.ts are unrelated.",
    );
    assert!(
        own_change_consequences(
            &[longer],
            &own(&["src/DocumentService.java", "web/index.ts"]),
            None
        )
        .is_empty()
    );
    assert_eq!(
        own_change_tokens(&own(&["web/index.ts"]), None),
        ["web/index.ts"]
    );
    assert!(own_change_tokens(&own(&[".marvin/backlog/a.md"]), None).is_empty());
    let g = WorkflowGap {
        own_consequences: own_change_consequences(&[openapi], &files, None),
        ..gap()
    };
    assert!(has_workflow_gap(&g));
    let (reason, prompt) = build_reconcile_prompt(&g);
    assert!(reason.contains("ADR-0121"));
    for part in [
        "teach-the-enum",
        "fix it now",
        "backlog_resolve … keep",
        "do NOT claim scope met",
    ] {
        assert!(prompt.contains(part), "{part}");
    }
}
