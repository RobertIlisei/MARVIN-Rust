//! The original's cases about runs, verification and the user's verbs
//! (`practice.test.ts`, `practice-phases.test.ts`).

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_base::js;
use marvin_practice_loop::actions::{Approve, NewSkillRule, Refused, RulePatch};
use marvin_practice_loop::fit::{Sample, fit_weights, spearman};
use marvin_practice_loop::run::{
    Factors, RunOptions, ScoreInput, Weights, score_factors, score_with_weights,
};
use marvin_practice_loop::{draft, texts};
use serde_json::{Value, json};

fn why<T: std::fmt::Debug>(r: Result<T, Refused>) -> String {
    match r {
        Err(Refused::No(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

fn at(value: &Value) -> i64 {
    js::date_parse(value.as_str().unwrap()).unwrap()
}

fn score(kind: &str, sessions: f64, cost: f64, rate: Option<f64>, since: f64) -> f64 {
    let config = texts::get().default_config.clone();
    let input = ScoreInput {
        kind,
        distinct_sessions: sessions,
        cost_total: cost,
        rate,
        sessions_since_last_seen: since,
    };
    score_with_weights(
        &score_factors(&input, &config),
        &Weights::of(&config["weights"]),
    )
}

#[test]
fn scores_match_the_worked_examples() {
    let near = |a: f64, b: f64| assert!((a - b).abs() < 0.005, "{a} {b}");
    near(score("ship.unreviewed", 3.0, 3.0, Some(1.0), 0.0), 0.89);
    near(
        score("graph.first.skipped", 3.0, 21.0, Some(3.0 / 40.0), 0.0),
        0.64,
    );
    assert!(score("cache.recreated", 3.0, 2_400_000.0, None, 0.0) < 0.89);
    assert!(
        score("turn.stalled", 4.0, 7200.0, Some(0.5), 20.0)
            < score("turn.stalled", 4.0, 7200.0, Some(0.5), 0.0)
    );
}

#[test]
fn day_one_observes_day_three_proposes_and_successes_become_practice() {
    let w = World::new();
    w.put("a", &bad("2026-09-01"), w.day(1));
    let one = w.run(w.day(1) + 1);
    assert_eq!(one["sessionsRead"], 1);
    assert!(one["findingsNew"].as_u64().unwrap() >= 7);
    assert_eq!(one["proposed"], 0);
    assert_eq!(w.state("ship.unreviewed"), "observed");

    w.put("b", &bad("2026-09-02"), w.day(2));
    let two = w.run(w.day(2) + 1);
    assert_eq!(two["sessionsRead"], 1);
    assert!(two["recurring"].as_u64().unwrap() >= 7);
    assert_eq!(two["proposed"], 0);

    w.put("c", &bad("2026-09-03"), w.day(3));
    for n in 1..=3 {
        w.put(
            &format!("g{n}"),
            &good(&format!("2026-09-0{n}")),
            w.day(n) + 10,
        );
    }
    let three = w.run(w.day(3) + 100);
    assert!(three["proposed"].as_u64().unwrap() >= 3);
    assert_eq!(w.state("ship.unreviewed"), "proposed");
    assert_eq!(w.finding("ship.unreviewed")["rate"], 0.5);
    assert_eq!(w.state("ship.reviewed"), "practice");
    assert!(["report", "observed"].contains(&w.state("cache.recreated").as_str()));
    assert_ne!(w.state("error.repeated"), "proposed");
    // Proposing writes no rule: that is the user's.
    assert!(w.store.rules().is_empty());
}

#[test]
fn a_session_that_grew_is_counted_again_and_not_twice() {
    let w = World::new();
    w.put("a", &bad("2026-09-01"), w.day(1));
    w.run(w.day(1) + 1);
    w.put("a", &bad("2026-09-01"), w.day(1) + 5);
    assert_eq!(w.run(w.day(1) + 10)["sessionsRead"], 1);
    assert_eq!(w.finding("ship.unreviewed")["distinctSessions"], 1);
}

#[test]
fn approve_regressed_and_escalation_stops_at_the_top() {
    let w = World::new();
    w.three_bad();
    w.store
        .approve(P, "ship.unreviewed", &Approve::default())
        .unwrap();
    assert_eq!(w.state("ship.unreviewed"), "active");
    let rules = w.store.rules();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["tier"], "deny");
    // A deny has its way out.
    assert!(rules[0]["trigger"]["requireSkillThisSession"].is_array());
    assert_eq!(
        why(w.store.approve(P, "cache.recreated", &Approve::default())),
        "cache.recreated is report-only — no rule template"
    );
    assert_eq!(
        why(w.store.approve(P, "ship.unreviewed", &Approve::default())),
        "already has an active rule"
    );
    assert_eq!(
        why(w.store.approve(P, "no.such", &Approve::default())),
        "unknown finding no.such"
    );

    let accepted = at(&rules[0]["acceptedAt"]);
    w.put("d", &bad("2027-01-04"), accepted + 1000);
    // One recurring session is not evidence; two are.
    assert_eq!(w.run(accepted + 2000)["regressed"], 0);
    assert_eq!(w.state("ship.unreviewed"), "active");
    w.put("d2", &bad("2027-01-05"), accepted + 1500);
    assert_eq!(w.run(accepted + 3000)["regressed"], 1);
    assert_eq!(w.state("ship.unreviewed"), "regressed");
    assert_eq!(
        why(w.store.escalate(P, "ship.unreviewed")),
        "already at the top tier"
    );

    let graph = w
        .store
        .approve(P, "graph.first.skipped", &Approve::default())
        .unwrap();
    assert_eq!(graph["tier"], "nudge");
    let since = at(&graph["acceptedAt"]);
    w.put("e", &bad("2027-01-06"), since + 1000);
    w.put("e2", &bad("2027-01-07"), since + 1500);
    w.run(js::now_ms() + 5000);
    assert_eq!(w.state("graph.first.skipped"), "regressed");
    // Nothing moves a tier but the user.
    assert_eq!(w.store.rules()[1]["tier"], "nudge");
    // A stop would have no way out that MARVIN sees, so there is none.
    assert!(why(w.store.escalate(P, "graph.first.skipped")).contains("only remind"));
    assert_eq!(w.state("graph.first.skipped"), "regressed");
}

/// A level a rule of the user's does not have is refused; one stored earlier
/// works as it can, and its row says so.
#[test]
fn a_rule_of_the_users_has_only_levels_that_do_something() {
    let w = World::new();
    w.three_bad();
    let approve = |id: &str| w.store.approve(P, id, &Approve::default()).unwrap();
    let (graph, advice) = (approve("graph.first.skipped"), approve("scope.met.missing"));
    let shown = |rule: &Value| {
        let rows = w.store.view(P).unwrap()["rules"].clone();
        let rows = rows.as_array().unwrap().clone();
        rows.into_iter().find(|r| r["id"] == rule["id"]).unwrap()
    };
    assert_eq!(shown(&graph)["levels"], json!(["nudge", "prompt"]));
    assert_eq!(shown(&advice)["levels"], json!(["prompt"]));
    assert_eq!(
        shown(&graph)["ruleSay"],
        "Before the fifth source file of a turn, the assistant asks the code graph."
    );
    let deny = RulePatch {
        tier: Some("deny"),
        ..RulePatch::default()
    };
    let set = |rule: &Value| w.store.update_rule(rule["id"].as_str().unwrap(), &deny);
    assert!(why(set(&graph)).contains("only remind"));
    assert!(why(set(&advice)).contains("only be advice"));
    w.store
        .rules
        .update(|rows| {
            let row = rows.iter_mut().find(|r| r["id"] == graph["id"]).unwrap();
            row["tier"] = "deny".into();
            row["message"] = "In my words.".into();
            ((), true)
        })
        .unwrap();
    let row = shown(&graph);
    assert_eq!(row["tier"], "nudge");
    assert_eq!(
        row["note"],
        "“Stop” isn't available for this rule. It reminds. You can switch it off."
    );
    // The sentence is about MARVIN's words.
    assert!(row.get("ruleSay").is_none());
}

#[test]
fn a_quiet_window_confirms_and_a_retired_rule_returns_the_finding() {
    let w = World::new();
    w.three_bad();
    let rule = w
        .store
        .approve(P, "ship.unreviewed", &Approve::default())
        .unwrap();
    let accepted = at(&rule["acceptedAt"]);
    for i in 1..=5 {
        w.put(
            &format!("q{i}"),
            &good(&format!("2026-09-1{i}")),
            accepted + i * 1000,
        );
    }
    assert_eq!(w.run(accepted + 10_000)["confirmed"], 1);
    assert_eq!(w.state("ship.unreviewed"), "confirmed");
    assert_eq!(w.finding("ship.unreviewed")["sessionsAfter"], 5);

    let retire = RulePatch {
        status: Some("retired"),
        ..RulePatch::default()
    };
    w.store
        .update_rule(rule["id"].as_str().unwrap(), &retire)
        .unwrap();
    w.run(accepted + 11_000);
    assert_eq!(w.state("ship.unreviewed"), "proposed");
    assert!(w.finding("ship.unreviewed").get("ruleId").is_none());
}

fn quiet_then_bad(w: &World, project: &str, fixed_at: i64) {
    w.session(project, "bad-again", &bad("2027-01-20"), fixed_at + 1000);
    w.session(project, "bad-again-2", &bad("2027-01-21"), fixed_at + 1500);
    w.report(project, fixed_at + 2000);
}

#[test]
fn fixed_is_verified_like_a_rule_without_one() {
    let w = World::new();
    w.three_bad();
    w.store
        .mark_fixed(P, "ship.unreviewed", "ADR-0104 gate")
        .unwrap();
    assert_eq!(w.state("ship.unreviewed"), "fixed");
    assert_eq!(
        why(w.store.mark_fixed(P, "ship.reviewed", "x")),
        "unknown or success finding"
    );
    let fixed_at = at(&w.finding("ship.unreviewed")["fixedAt"]);
    for i in 1..=5 {
        w.put(
            &format!("q{i}"),
            &good(&format!("2026-09-1{i}")),
            fixed_at + i * 1000,
        );
    }
    assert_eq!(w.run(fixed_at + 10_000)["confirmed"], 1);
    assert_eq!(w.state("ship.unreviewed"), "confirmed");

    w.store
        .mark_fixed(P, "graph.first.skipped", "pre-orientation")
        .unwrap();
    let second = at(&w.finding("graph.first.skipped")["fixedAt"]);
    quiet_then_bad(&w, P, second);
    let f = w.finding("graph.first.skipped");
    assert_eq!(f["recurrenceAfter"], 2);
    assert_eq!(f["sessionsAfter"], 7);
    assert_eq!(f["state"], "confirmed");
    assert!(w.store.rules().is_empty());
}

#[test]
fn a_fix_with_nothing_quiet_after_it_regresses() {
    let w = World::new();
    w.three_bad();
    w.store
        .mark_fixed(P, "graph.first.skipped", "pre-orientation")
        .unwrap();
    let fixed_at = at(&w.finding("graph.first.skipped")["fixedAt"]);
    quiet_then_bad(&w, P, fixed_at);
    assert_eq!(w.state("graph.first.skipped"), "regressed");
    assert!(w.finding("graph.first.skipped").get("ruleId").is_none());
    assert_eq!(
        why(w.store.escalate(P, "graph.first.skipped")),
        "no rule to escalate"
    );
}

#[test]
fn a_fix_keeps_its_baseline_after_the_sessions_age_out() {
    let w = World::new();
    w.three_bad();
    w.store
        .mark_fixed(P, "ship.unreviewed", "ADR-0104 gate")
        .unwrap();
    let f = w.finding("ship.unreviewed");
    assert_eq!(f["baseline"]["hits"], 3);
    assert!(f["baseline"]["rate"].as_f64().unwrap() > 0.5);
    let later = at(&f["fixedAt"]) + 60 * DAY;
    let day = js::iso(later)[..10].to_string();
    for i in 1..=20 {
        w.put(&format!("late-good-{i}"), &good(&day), later + i * 1000);
    }
    w.put("late-bad-1", &bad(&day), later + 30_000);
    w.put("late-bad-2", &bad(&day), later + 31_000);
    w.run(later + 60_000);
    let f = w.finding("ship.unreviewed");
    assert_eq!(f["recurrenceAfter"], 2);
    assert_eq!(f["sessionsAfter"], 22);
    assert!((f["rateAfter"].as_f64().unwrap() - 2.0 / 22.0).abs() < 1e-9);
    assert_eq!(f["state"], "confirmed");
}

#[test]
fn old_sessions_leave_every_count_and_reset_keeps_the_rule() {
    let w = World::new();
    w.three_bad();
    let later = w.day(3) + 60 * DAY;
    w.run(later);
    assert!(w.finding("ship.unreviewed").is_null());
    assert_eq!(
        w.store.ledger(P)["watermarks"].as_object().unwrap().len(),
        3
    );
    w.store.write_config(&json!({ "windowDays": 365 })).unwrap();
    let backtest = RunOptions {
        now_ms: later,
        live_grace_ms: 0.0,
        force: true,
        ..RunOptions::default()
    };
    let record = w.store.run(P, &backtest).unwrap().record;
    assert_eq!(record["trigger"], "backtest");
    assert_eq!(w.finding("ship.unreviewed")["distinctSessions"], 3);

    let rule = w
        .store
        .approve(P, "ship.unreviewed", &Approve::default())
        .unwrap();
    w.store.reset_ledger(P).unwrap();
    assert!(
        w.store.ledger(P)["findings"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    assert_eq!(w.store.rules().len(), 1);
    w.run(later);
    let f = w.finding("ship.unreviewed");
    assert_eq!(f["state"], "active");
    assert_eq!(f["ruleId"], rule["id"]);
    assert_eq!(w.store.rules().len(), 1);
}

#[test]
fn a_namespaced_failure_rates_on_its_skill_and_dismissing_retires_the_rule() {
    let w = World::new();
    for n in 1..=3 {
        let a = format!("2026-09-0{n}T10:00:00Z");
        let b = format!("2026-09-0{n}T11:00:00Z");
        let mut all = lines(Turn {
            at: &a,
            tools: vec![tool("Skill", json!({ "skill": "pr-review" }))],
            text: "?",
            ..Turn::default()
        });
        let read = json!({ "file_path": "/h/x/.claude/skills/server-ssh/SKILL.md" });
        all.extend(lines(Turn {
            at: &b,
            tools: vec![tool("Read", read)],
            text: "?",
            ..Turn::default()
        }));
        w.put(&format!("s{n}"), &jsonl(&all), w.day(n));
    }
    w.run(w.day(3) + 1);
    let id = "skill.bypassed:server-ssh";
    assert_eq!(w.finding(id)["rate"], 1);
    assert_eq!(w.finding("skill.invoked:pr-review")["distinctSessions"], 3);
    assert_eq!(w.state(id), "proposed");
    w.store.approve(P, id, &Approve::default()).unwrap();
    w.store.dismiss(P, id, "reads are fine here").unwrap();
    assert_eq!(w.store.rules()[0]["status"], "retired");
    assert!(w.finding(id).get("ruleId").is_none());
    // Retiring stays: undoing the dismissal does not bring the rule back.
    assert!(w.store.undismiss(P, id).unwrap());
    assert_eq!(w.store.rules()[0]["status"], "retired");
}

#[test]
fn a_dismissal_can_be_undone_and_undo_says_what_it_refuses() {
    let w = World::new();
    w.three_bad();
    let id = "graph.first.skipped";
    assert!(why(w.store.undismiss(P, id)).contains("not dismissed"));
    assert_eq!(
        why(w.store.undismiss(P, "no.such.finding")),
        "no such finding"
    );
    w.store.dismiss(P, id, "scouting is fine here").unwrap();
    assert_eq!(w.state(id), "dismissed");
    // No rule hung off it, so none stays off.
    assert!(!w.store.undismiss(P, id).unwrap());
    let f = w.finding(id);
    assert_eq!(f["state"], "proposed");
    for key in ["dismissedAt", "dismissReason", "dismissedAtSessions"] {
        assert!(f.get(key).is_none(), "{key}");
    }
    w.run(w.day(3) + 2);
    assert_eq!(w.state(id), "proposed");
}

#[test]
fn solved_can_be_taken_back() {
    let w = World::new();
    w.three_bad();
    let id = "graph.first.skipped";
    w.store.mark_fixed(P, id, "a new script").unwrap();
    assert!(!w.store.undismiss(P, id).unwrap());
    let f = w.finding(id);
    assert_eq!(f["state"], "proposed");
    for key in ["fixedAt", "fixNote", "baseline", "sessionsAfter"] {
        assert!(f.get(key).is_none(), "{key}");
    }
    // With a rule of its own it goes back to that rule's check.
    w.store.approve(P, id, &Approve::default()).unwrap();
    w.store.mark_fixed(P, id, "another script").unwrap();
    assert!(!w.store.undismiss(P, id).unwrap());
    assert_eq!(w.state(id), "active");
    w.run(js::now_ms() + 1000);
    assert_eq!(w.state(id), "active");
    assert_eq!(w.finding(id)["baseline"]["hits"], 3);
}

/// A finding that is solved while its rule stands is judged from that day.
#[test]
fn solved_beside_a_rule_is_judged_from_when_it_was_solved() {
    let w = World::new();
    w.three_bad();
    let id = "ship.unreviewed";
    let rule = w.store.approve(P, id, &Approve::default()).unwrap();
    let accepted = at(&rule["acceptedAt"]);
    for (name, day) in [("d", 1000), ("d2", 1500)] {
        w.put(name, &bad("2027-01-04"), accepted + day);
    }
    w.run(accepted + 3000);
    assert_eq!(w.state(id), "regressed");
    w.store.mark_fixed(P, id, "a hook in the project").unwrap();
    w.store
        .update_ledger(P, |ledger| {
            ledger["findings"][id]["fixedAt"] = "2027-02-01T00:00:00.000Z".into();
            ((), true)
        })
        .unwrap();
    w.run(accepted + 4000);
    assert_eq!(w.state(id), "fixed");
    assert_eq!(w.finding(id)["recurrenceAfter"], 0);
}

#[test]
fn dismiss_holds_until_the_sessions_double() {
    let w = World::new();
    w.three_bad();
    let id = "graph.first.skipped";
    w.store.dismiss(P, id, "scouting is fine here").unwrap();
    for (name, d) in [("d", 4), ("e", 5)] {
        w.put(name, &bad(&format!("2026-09-0{d}")), w.day(d));
    }
    w.run(w.day(5) + 1);
    assert_eq!(w.state(id), "dismissed");
    w.put("f", &bad("2026-09-06"), w.day(6));
    w.run(w.day(6) + 1);
    assert_eq!(w.state(id), "proposed");
    let view = w.store.view(P).unwrap();
    assert!(view["findings"][0]["value"].as_f64() >= view["findings"][1]["value"].as_f64());
    assert_eq!(view["lastRun"]["trigger"], "manual");
}

#[test]
fn opt_in_follows_the_ledgers_and_the_users_choice() {
    let w = World::new();
    assert_eq!(w.store.config()["enabled"], false);
    w.put("a", &bad("2026-09-01"), w.day(1));
    // A run by hand is one run, and the other settings do not turn it on.
    w.run(w.day(1) + 1);
    assert_eq!(w.store.config()["enabled"], false);
    w.store.write_config(&json!({ "hour": 4 })).unwrap();
    assert_eq!(w.store.config()["enabled"], false);
    // An install whose loop ran before there was a choice.
    std::fs::remove_file(w.store.data.0.join("practice/config.json")).unwrap();
    assert_eq!(w.store.config()["enabled"], true);
    w.run(w.day(2) + 1);
    assert_eq!(w.store.config()["enabled"], true);
    w.store.write_config(&json!({ "enabled": false })).unwrap();
    assert_eq!(w.store.config()["enabled"], false);
    let fresh = World::new();
    fresh
        .store
        .write_config(&json!({ "enabled": true }))
        .unwrap();
    assert_eq!(fresh.store.config()["enabled"], true);
}

#[test]
fn builtin_rows_are_seeded_by_the_read_alone() {
    let w = World::new();
    w.three_bad();
    assert!(w.store.rules().is_empty());
    let view = w.store.view(P).unwrap();
    let ids: Vec<&str> = view["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .collect();
    assert_eq!(ids, marvin_practice::BUILTIN_RULE_IDS);
    // And once.
    w.store.view(P).unwrap();
    assert_eq!(w.store.rules().len(), ids.len());
}

#[test]
fn a_skill_rule_is_built_here_and_refuses_what_it_cannot() {
    let w = World::new();
    let spec = NewSkillRule {
        skills: vec![json!("quill-check"), json!("bad name!"), json!(7)],
        paths: Some(json!(["src/**"])),
        ..NewSkillRule::default()
    };
    let rule = w.store.create_skill_rule(P, &spec).unwrap();
    assert_eq!(rule["tier"], "deny");
    assert_eq!(rule["scope"]["projectId"], P);
    assert_eq!(
        rule["trigger"]["requireSkillThisSession"],
        json!(["quill-check"])
    );
    assert_eq!(rule["trigger"]["tool"], "^Bash$");
    assert_eq!(
        why(w.store.create_skill_rule(P, &NewSkillRule::default())),
        "name at least one skill"
    );
    let bad_paths = NewSkillRule {
        paths: Some(json!([7])),
        ..spec
    };
    assert_eq!(
        why(w.store.create_skill_rule(P, &bad_paths)),
        "no usable path pattern"
    );
    assert_eq!(w.store.rules().len(), 1);
}

#[test]
fn update_rule_never_takes_a_global_rule_back() {
    let w = World::new();
    w.three_bad();
    let rule = w
        .store
        .approve(P, "ship.unreviewed", &Approve::default())
        .unwrap();
    let id = rule["id"].as_str().unwrap();
    let scope = |global| RulePatch {
        global: Some(global),
        ..RulePatch::default()
    };
    assert!(w.store.update_rule(id, &scope(true)).unwrap()["scope"]["projectId"].is_null());
    assert!(w.store.update_rule(id, &scope(false)).unwrap()["scope"]["projectId"].is_null());
    assert_eq!(
        why(w.store.update_rule("no-such", &scope(true))),
        "unknown rule"
    );
}

fn sample(recurrence: f64, cost: f64, label: Option<f64>, share: f64) -> Sample {
    Sample {
        factors: Factors {
            recurrence,
            cost,
            rate: 0.5,
            reliability: 0.8,
            actionability: 1.0,
            decay: 0.0,
        },
        label,
        cost_share: share,
    }
}

#[test]
fn spearman_is_one_on_a_monotone_pair_and_zero_when_degenerate() {
    assert!((spearman(&[1.0, 2.0, 3.0], &[10.0, 20.0, 30.0]) - 1.0).abs() < 1e-9);
    assert_eq!(spearman(&[1.0, 1.0, 1.0], &[1.0, 2.0, 3.0]), 0.0);
    assert_eq!(spearman(&[1.0, 2.0], &[1.0, 2.0]), 0.0);
}

#[test]
fn the_fit_follows_labels_or_cost_share_and_writes_only_when_applied() {
    let current = Weights::of(&texts::get().default_config["weights"]);
    // Cost predicts the outcome, recurrence predicts its opposite.
    let labelled: Vec<Sample> = (0..10)
        .map(|i| {
            let x = f64::from(i) / 10.0;
            sample(1.0 - x, x, Some(if i < 5 { 0.0 } else { 1.0 }), 0.1)
        })
        .collect();
    let fit = fit_weights(&labelled, current);
    assert_eq!(fit["method"], "spearman-labels");
    assert!(fit["weights"]["cost"].as_f64().unwrap() > current.cost);
    let sum: f64 = ["recurrence", "cost", "rate", "reliability", "actionability"]
        .iter()
        .map(|k| fit["weights"][*k].as_f64().unwrap())
        .sum();
    assert!((sum - 1.0).abs() < 0.01);

    let few: Vec<Sample> = (0..4)
        .map(|i| sample(f64::from(i) / 4.0, 0.2, None, f64::from(i) / 6.0))
        .collect();
    assert_eq!(fit_weights(&few, current)["method"], "rank-cost-share");

    let w = World::new();
    w.three_bad();
    let config = || std::fs::read_to_string(w.root().join("practice/config.json")).unwrap();
    let before = config();
    let fit = w.store.fit(&[]);
    assert_eq!(config(), before);
    assert_eq!(
        w.store.config()["weights"],
        texts::get().default_config["weights"]
    );
    w.store.apply_fit(&fit).unwrap();
    assert_eq!(w.store.config()["weights"], fit["weights"]);
    assert_eq!(w.store.config()["fit"]["method"], fit["method"]);
}

/// Three bad sessions in `project`, the rule approved, a quiet window after it.
fn confirmed_in(w: &World, project: &str) -> Value {
    for d in 1..=3 {
        w.session(
            project,
            &format!("{project}-b{d}"),
            &bad(&format!("2026-01-0{d}")),
            w.day(d),
        );
    }
    w.report(project, w.day(3) + 1);
    let rule = w
        .store
        .approve(project, "turn.stalled", &Approve::default())
        .unwrap();
    let accepted = at(&rule["acceptedAt"]);
    for i in 1..=5 {
        w.session(
            project,
            &format!("{project}-q{i}"),
            &good(&format!("2026-09-1{i}")),
            accepted + i * 1000,
        );
    }
    w.report(project, accepted + 10_000);
    assert_eq!(
        w.store.ledger(project)["findings"]["turn.stalled"]["state"],
        "confirmed"
    );
    rule
}

#[test]
fn a_rule_confirmed_elsewhere_is_offered_adopted_and_then_suggested_global() {
    let w = World::new();
    let source = confirmed_in(&w, "p-other");
    let view = w.store.view("p-other").unwrap();
    let mine = |v: &Value| {
        v["rules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["fingerprint"] == "turn.stalled")
            .cloned()
            .unwrap_or_default()
    };
    assert!(mine(&view).get("suggestGlobal").is_none());
    // As in the original, a fingerprint a built-in row holds is never offered.

    let here = w.store.view(P).unwrap();
    assert_eq!(here["starters"][0]["ruleId"], source["id"]);
    assert_eq!(here["starters"][0]["confirmedIn"], json!(["p-other"]));
    // Offering is not adopting.
    assert!(mine(&here).is_null());
    let copy = w.store.adopt(P, source["id"].as_str().unwrap()).unwrap();
    assert_ne!(copy["id"], source["id"]);
    assert_eq!(copy["scope"]["projectId"], P);
    assert_eq!(copy["metrics"]["fired"], 0);
    assert_eq!(w.state("turn.stalled"), "active");
    assert_eq!(
        why(w.store.adopt(P, source["id"].as_str().unwrap())),
        "this project already has a rule for that finding"
    );
    assert_eq!(why(w.store.adopt(P, "no-such")), "unknown or retired rule");

    let accepted = at(&copy["acceptedAt"]);
    for i in 1..=5 {
        w.put(
            &format!("q{i}"),
            &good(&format!("2026-09-1{i}")),
            accepted + i * 1000,
        );
    }
    w.run(accepted + 10_000);
    let both = mine(&w.store.view(P).unwrap());
    assert_eq!(both["suggestGlobal"], true);
    assert_eq!(both["confirmedIn"], 2);
    // Suggested only: the scope is the user's to change.
    assert_eq!(both["scope"]["projectId"], P);
}

#[test]
fn the_draft_packet_holds_aggregates_and_the_answer_is_two_lines() {
    let w = World::new();
    fs::write(w.work(P).join("CLAUDE.md"), "# Keep the kestrel tidy\n").unwrap();
    w.three_bad();
    let packet = draft::packet(&w.store, P, "ship.unreviewed").unwrap();
    let prompt = draft::render(&packet);
    assert!(prompt.contains("Finding: ship.unreviewed"));
    assert!(prompt.contains("Keep the kestrel tidy"));
    for said in ["fix the login flow", "Done with the edits.", "look around"] {
        assert!(!prompt.contains(said), "{said}");
    }
    assert!(draft::packet(&w.store, P, "scope.met.present").is_none());
    assert!(draft::packet(&w.store, P, "no.such").is_none());
    assert_eq!(
        draft::parse("Message: review first\nRationale: seen often"),
        Some(("review first".into(), "seen often".into()))
    );
    assert_eq!(draft::parse("nothing here"), None);

    // A CLAUDE.md that leads out of the project is not sent.
    let outside = w.root().join("secret.txt");
    fs::write(&outside, "do not send").unwrap();
    fs::remove_file(w.work(P).join("CLAUDE.md")).unwrap();
    std::os::unix::fs::symlink(&outside, w.work(P).join("CLAUDE.md")).unwrap();
    let packet = draft::packet(&w.store, P, "ship.unreviewed").unwrap();
    assert!(!draft::render(&packet).contains("do not send"));
}

#[test]
fn a_claude_md_over_a_mebibyte_is_not_sent() {
    let w = World::new();
    w.three_bad();
    let file = w.work(P).join("CLAUDE.md");
    for (bytes, sent) in [(1024 * 1024, true), (1024 * 1024 + 1, false)] {
        fs::write(&file, "k".repeat(bytes)).unwrap();
        let packet = draft::packet(&w.store, P, "ship.unreviewed").unwrap();
        assert_eq!(draft::render(&packet).contains("kkkkkkkk"), sent, "{bytes}");
    }
}

#[test]
fn a_ledger_with_a_record_that_is_not_one_is_refused_and_left_alone() {
    let w = World::new();
    w.put("a", &bad("2026-01-01"), w.day(1));
    let path = w.store.ledger_path(P).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let ledger = |field: &str, value: Option<Value>| {
        let mut ledger = json!({
            "version": 1, "projectId": P, "extractorVersion": texts::get().extractor_version,
            "watermarks": {}, "findings": {}, "runs": [], "added": true,
        });
        match value {
            Some(value) => ledger[field] = value,
            None => {
                ledger.as_object_mut().unwrap().remove(field);
            }
        }
        format!("{ledger}")
    };
    let options = |force| RunOptions {
        now_ms: w.day(2),
        live_grace_ms: 0.0,
        force,
        ..RunOptions::default()
    };
    let broken = [
        ("findings", Some(json!({ "x": { "kept": 1 } }))),
        ("findings", Some(json!({ "x": null }))),
        ("findings", Some(json!({ "x": 7 }))),
        (
            "findings",
            Some(json!({ "x": { "sessions": { "s": null } } })),
        ),
        ("findings", Some(Value::Null)),
        ("findings", None),
        ("watermarks", Some(json!({ "gone": null }))),
        ("watermarks", Some(Value::Null)),
        ("runs", Some(json!({}))),
        ("runs", None),
    ];
    for (field, value) in broken {
        let written = ledger(field, value);
        fs::write(&path, &written).unwrap();
        assert!(w.store.run(P, &options(false)).is_err(), "{written}");
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
    }

    // A forced run starts the watermarks over before it reads them.
    fs::write(&path, ledger("watermarks", Some(json!({ "gone": null })))).unwrap();
    assert!(w.store.run(P, &options(true)).is_ok());
    // "Clear the findings" reads nothing of what was there.
    fs::write(&path, ledger("findings", None)).unwrap();
    w.store.reset_ledger(P).unwrap();
    assert!(w.store.ledger(P)["findings"].is_object());
}

#[test]
fn adopting_into_a_ledger_without_findings_leaves_it_alone() {
    let w = World::new();
    let spec = NewSkillRule {
        skills: vec!["quill-check".into()],
        ..NewSkillRule::default()
    };
    let mut source = w.store.create_skill_rule("p-other", &spec).unwrap();
    // Only a rule with a finding behind it is one to adopt.
    source["fingerprint"] = "ship.unreviewed".into();
    w.store
        .rules
        .update(|rules| {
            rules[0] = source.clone();
            ((), true)
        })
        .unwrap();
    let path = w.store.ledger_path(P).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let written = r#"{"version":1,"runs":[],"watermarks":{}}"#;
    fs::write(&path, written).unwrap();
    assert!(w.store.adopt(P, source["id"].as_str().unwrap()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), written);
}
