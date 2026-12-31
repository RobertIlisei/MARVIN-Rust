//! What a user can do with a practice without changing MARVIN: pick where a
//! rule works, write one, try it, keep it in the project, and trust the verdict.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_base::js;
use marvin_practice::{Said, Spoken};
use marvin_practice_loop::actions::{Approve, Refused, RulePatch};
use marvin_practice_loop::extract::{self, Options, parse_session};
use marvin_practice_loop::own::OwnRule;
use marvin_practice_loop::{project_line, routes, texts};
use serde_json::{Map, Value, json};

fn why<T: std::fmt::Debug>(r: Result<T, Refused>) -> String {
    match r {
        Err(Refused::No(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

fn row(view: &Value, id: &str) -> Value {
    let findings = view["findings"].as_array().unwrap();
    findings
        .iter()
        .find(|f| f["id"] == id)
        .cloned()
        .unwrap_or_default()
}

/// The rules that are not MARVIN's own.
fn users_rules(w: &World) -> Vec<Value> {
    let mut rules = w.store.rules();
    rules.retain(|r| r["builtin"] != true);
    rules
}

/// A ledger of `sessions` sessions, all of day 2, with these findings.
fn ledger(w: &World, sessions: usize, findings: &[(&str, &str, Vec<usize>)]) {
    let version = texts::get().extractor_version;
    let at = w.day(2);
    let entry = json!({ "count": 5, "cost": 5, "lastAt": js::iso(at), "detail": "d", "mtime": at });
    let findings: Map<String, Value> = findings
        .iter()
        .map(|(id, state, seen)| {
            let kind = id.split(':').next().unwrap();
            let seen: Map<String, Value> = seen
                .iter()
                .map(|i| (format!("s{i}"), entry.clone()))
                .collect();
            let mut f = json!({
                "id": id, "kind": kind, "polarity": texts::get().polarity[kind], "state": state,
                "extractorVersion": version, "firstSeen": js::iso(at), "lastSeen": js::iso(at),
                "sessions": seen, "distinctSessions": 0, "costTotal": 0, "rate": null, "value": 0,
            });
            if *state == "fixed" {
                f["fixedAt"] = js::iso(w.day(1)).into();
            }
            ((*id).to_string(), f)
        })
        .collect();
    let watermarks: Map<String, Value> = (0..sessions)
        .map(|i| (format!("s{i}"), json!({ "mtime": at, "size": 1 })))
        .collect();
    let ledger = json!({
        "version": 1, "projectId": P, "extractorVersion": version,
        "watermarks": watermarks, "findings": findings, "runs": [],
    });
    let path = w.store.ledger_path(P).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, ledger.to_string()).unwrap();
    w.run(w.day(3));
}

// ---- verdicts -------------------------------------------------------------

const GATE: &str = "hook.deny.repeated:graphify-first";

/// A fix, and `sessions` sessions after it: `failed` with the failure, `right`
/// with its paired success.
fn verdict(kind: &str, failed: usize, right: usize, sessions: usize) -> String {
    let w = World::new();
    let mut findings = vec![(kind, "fixed", (0..failed).collect())];
    if let Some(pair) = texts::get().success_pair[kind].as_str() {
        findings.push((pair, "practice", (failed..failed + right).collect()));
    }
    ledger(&w, sessions, &findings);
    w.state(kind)
}

#[test]
fn a_rare_failure_is_not_a_regression() {
    assert_eq!(verdict(GATE, 3, 0, 2216), "confirmed");
    assert_eq!(verdict("ship.unreviewed", 22, 2194, 2216), "confirmed");
}

/// A review that found nothing is counted nowhere, so there is no share to say.
#[test]
fn a_review_whose_findings_were_left_has_no_rate() {
    let w = World::new();
    let seen = [
        ("review.ignored", "observed", vec![0, 1, 2]),
        ("review.acted", "observed", vec![3, 4]),
        ("command.retried", "observed", vec![0, 1, 2]),
        ("command.adapted", "observed", vec![3, 4]),
    ];
    ledger(&w, 6, &seen);
    assert!(w.finding("review.ignored")["rate"].is_null());
    assert!(w.finding("command.retried")["rate"].is_number());
}

#[test]
fn a_failure_among_few_chances_still_is_one() {
    // 3 of the 11 commits it could happen in, whatever else the project did.
    assert_eq!(verdict("ship.unreviewed", 3, 8, 2216), "regressed");
    assert_eq!(verdict(GATE, 3, 0, 20), "regressed");
    assert_eq!(verdict(GATE, 60, 0, 2216), "regressed");
}

// ---- what a commit takes --------------------------------------------------

fn bash(command: &str) -> Value {
    tool("Bash", json!({ "command": command }))
}
fn skill(name: &str) -> Value {
    tool("Skill", json!({ "skill": name }))
}
fn edit(path: &str) -> Value {
    tool("Edit", json!({ "file_path": path }))
}

fn session(turns: Vec<Vec<Value>>) -> String {
    turns
        .into_iter()
        .map(|tools| {
            jsonl(&lines(Turn {
                tools,
                ..Turn::default()
            }))
        })
        .collect()
}

fn ships(turns: Vec<Vec<Value>>) -> Vec<String> {
    let options = Options {
        turn_overbudget_usd: 10.0,
        areas: None,
    };
    extract::extract_all(&parse_session("s", &session(turns)), &options)
        .into_iter()
        .map(|o| o.fingerprint)
        .filter(|f| f.starts_with("ship."))
        .collect()
}

#[test]
fn a_commit_is_judged_by_the_files_it_takes() {
    let add = || bash("git add .gitlab-ci.yml docs/a.md");
    let commit = || bash("git commit -m 'one change'");
    let review = || skill("pr-review");
    // Staged by an earlier call, also of an earlier turn.
    assert_eq!(
        ships(vec![vec![review(), add(), commit()]]),
        ["ship.reviewed"]
    );
    assert_eq!(
        ships(vec![vec![add()], vec![commit()]]),
        ["ship.unreviewed"]
    );
    // Everything that was edited since the last commit.
    let all = |command: &str| {
        let ci = edit("/p/app/.gitlab-ci.yml");
        ships(vec![vec![review(), ci, bash(command)]])
    };
    assert_eq!(all("git add -A && git commit -m x"), ["ship.reviewed"]);
    assert_eq!(all("git add . && git commit -m x"), ["ship.reviewed"]);
    assert_eq!(all("git commit -am x"), ["ship.reviewed"]);
    // Edited but not taken.
    assert!(all("git add docs/a.md && git commit -m x").is_empty());
    // What one commit took is not in the next one.
    let two = vec![vec![add(), commit(), bash("git add docs/b.md"), commit()]];
    assert_eq!(ships(two), ["ship.unreviewed"]);
}

#[test]
fn a_commit_the_gate_sent_back_and_a_review_followed_is_reviewed() {
    let refused = || {
        json!({ "name": "Bash", "input": { "command": "git commit -m x" },
            "error": "ship-review gate: run pr-review first" })
    };
    let passes = || bash("git commit -m x");
    let one = vec![refused(), skill("marvin:pr-review"), passes()];
    assert_eq!(ships(vec![one]), ["ship.reviewed"]);
    // Refused in one turn, reviewed and committed in the next.
    let next = vec![skill("security-audit"), passes()];
    assert_eq!(ships(vec![vec![refused()], next]), ["ship.reviewed"]);
    // Twice refused, no review: the brake let it through.
    let brake = vec![refused(), refused(), passes()];
    assert_eq!(ships(vec![brake]), ["ship.unreviewed"]);
    // A rule that stops every time let nothing through: this commit is another
    // one, and nothing says that it needed a review.
    let held = || {
        json!({ "name": "Bash", "input": { "command": "git commit -m x" },
            "error": "ship-review gate: run pr-review first\n\nThis rule stops every time: \
                trying again does not lift it." })
    };
    assert!(ships(vec![vec![held(), held(), passes()]]).is_empty());
}

// ---- the shape of a plan --------------------------------------------------

#[test]
fn the_shape_of_a_plan_is_only_reported() {
    let w = World::new();
    ledger(
        &w,
        6,
        &[
            ("plan.horizontal", "observed", vec![0, 1, 2, 3]),
            ("plan.vertical", "observed", vec![3, 4]),
            ("plan.stale", "observed", vec![0, 4]),
        ],
    );
    assert_eq!(w.state("plan.horizontal"), "report");
    assert_eq!(
        why(w.store.approve(P, "plan.horizontal", &Approve::default())),
        "plan.horizontal is report-only — no rule template"
    );
}

#[test]
fn the_shape_of_a_plan_is_shown_only_when_such_plans_end_worse() {
    let shown = |bad_with: usize, bad_without: usize, each: usize| {
        let w = World::new();
        // The last session had both, so it says nothing about either.
        let both = each * 2;
        let trouble = (0..bad_with)
            .chain(each..each + bad_without)
            .chain([both])
            .collect();
        ledger(
            &w,
            both + 1,
            &[
                (
                    "plan.horizontal",
                    "observed",
                    (0..each).chain([both]).collect(),
                ),
                ("plan.vertical", "observed", (each..=both).collect()),
                ("plan.stale", "observed", trouble),
            ],
        );
        row(&w.store.view(P).unwrap(), "plan.horizontal")
    };
    // Too few to say, no difference, better, and a difference of chance.
    assert_eq!(shown(5, 0, 6), Value::Null);
    assert_eq!(shown(10, 10, 40), Value::Null);
    assert_eq!(shown(5, 20, 40), Value::Null);
    assert_eq!(shown(11, 10, 40), Value::Null);
    let worse = shown(30, 10, 40);
    assert_eq!(
        (&worse["state"], &worse["template"]),
        (&json!("report"), &json!(false))
    );
    assert_eq!(
        worse["compared"],
        json!({ "with": { "sessions": 40, "trouble": 30 }, "without": { "sessions": 40, "trouble": 10 } })
    );
    let advice = worse["advice"].as_str().unwrap();
    assert!(advice.contains("30 of 40"), "{advice}");
    assert!(advice.contains("10 of 40"), "{advice}");
}

// ---- what leaves the list -------------------------------------------------

/// `n` sessions in which nothing of note happened, after the third day.
fn quiet(w: &World, from: i64, n: i64) {
    let at = js::iso(w.day(4));
    let raw = jsonl(&[
        json!({ "type": "turn.user", "at": at, "message": "hello" }),
        json!({ "type": "turn.started", "at": at, "turnId": "q" }),
        json!({ "type": "turn.completed", "at": at }),
    ]);
    for i in from..from + n {
        w.put(&format!("q{i}"), &raw, w.day(4) + i * 1000);
    }
    w.run(w.day(5));
}

#[test]
fn a_finding_not_seen_in_fifty_sessions_leaves_the_list_and_can_return() {
    let w = World::new();
    w.three_bad();
    let reported = "error.repeated";
    assert_eq!(w.state(reported), "report");
    quiet(&w, 0, 49);
    assert_eq!(w.state("ship.unreviewed"), "proposed");
    quiet(&w, 49, 1);
    assert_eq!(w.state("ship.unreviewed"), "observed");
    assert!(w.finding("ship.unreviewed").get("proposedAt").is_none());
    assert_eq!(w.state(reported), "observed");
    // Seen again, it crosses the bar as any other.
    w.put("again", &bad("2026-01-06"), w.day(6));
    assert!(w.run(w.day(6) + 1)["proposed"].as_u64().unwrap() >= 1);
    assert_eq!(w.state("ship.unreviewed"), "proposed");
    // One that stays on the list is not proposed a second time.
    w.put("more", &bad("2026-01-07"), w.day(7));
    assert_eq!(w.run(w.day(7) + 1)["proposed"], 0);
}

#[test]
fn a_finding_below_the_bar_leaves_the_list() {
    let w = World::new();
    let id = "graph.first.skipped";
    ledger(
        &w,
        2000,
        &[
            (id, "proposed", vec![0, 1, 2]),
            ("graph.first.followed", "practice", (3..2000).collect()),
        ],
    );
    assert!(w.finding(id)["evidence"].as_f64().unwrap() < 0.5);
    assert_eq!(w.state(id), "observed");
}

#[test]
fn a_named_skill_is_judged_beside_the_times_the_same_skill_ran() {
    let w = World::new();
    ledger(
        &w,
        12,
        &[
            ("skill.named.unused:deploy", "observed", vec![0, 1, 2]),
            ("skill.named.unused:release", "observed", vec![0, 1, 2]),
            ("skill.invoked:deploy", "practice", (3..12).collect()),
        ],
    );
    assert_eq!(w.finding("skill.named.unused:deploy")["rate"], 0.25);
    assert_eq!(w.finding("skill.named.unused:release")["rate"], 1);
}

#[test]
fn a_finding_says_which_working_rule_covers_it() {
    let w = World::new();
    let seen = || vec![0, 1, 2];
    ledger(
        &w,
        6,
        &[
            ("ship.unreviewed", "proposed", seen()),
            ("skill.named.unused:deploy", "observed", seen()),
            (GATE, "proposed", seen()),
            ("hook.deny.repeated:subagent-read-only", "proposed", seen()),
            ("review.ignored", "proposed", seen()),
            ("skill.bypassed:deploy", "proposed", seen()),
            ("command.retried", "proposed", seen()),
        ],
    );
    let covered = |id: &str| row(&w.store.view(P).unwrap(), id)["coveredBy"].clone();
    let say = |rule: &str| texts::get().say[rule].clone();
    assert_eq!(covered("ship.unreviewed"), say("builtin:ship-review"));
    assert_eq!(
        covered("skill.named.unused:deploy"),
        say("builtin:skills-named")
    );
    assert_eq!(covered(GATE), say("builtin:graphify-first"));
    assert_eq!(covered("command.retried"), say("builtin:command-retry"));
    // The review rule does not see what became of a review's findings, and
    // advice covers nothing.
    for id in [
        "review.ignored",
        "skill.bypassed:deploy",
        "hook.deny.repeated:subagent-read-only",
    ] {
        assert_eq!(covered(id), Value::Null, "{id}");
    }
    // A rule of the user's that a reminder does not make superfluous stays a
    // decision; one beside a stop does not.
    w.store
        .approve(P, "command.retried", &Approve::default())
        .unwrap();
    assert_eq!(covered("command.retried"), Value::Null);
    w.store
        .approve(P, "ship.unreviewed", &Approve::default())
        .unwrap();
    assert_eq!(covered("ship.unreviewed"), say("builtin:ship-review"));
}

// ---- the user's own corrections -------------------------------------------

fn said(w: &World, id: &str, day: i64, record: Value) {
    let at = js::iso(w.day(day));
    let mut record = record;
    record["type"] = "turn.user".into();
    record["at"] = at.clone().into();
    let raw = jsonl(&[
        record,
        json!({ "type": "turn.started", "at": at, "turnId": id }),
        json!({ "type": "turn.completed", "at": at }),
    ]);
    w.put(id, &raw, w.day(day));
}

fn corrections(w: &World) -> Vec<String> {
    let ledger = w.store.ledger(P);
    let ids = ledger["findings"].as_object().unwrap().keys();
    ids.filter(|k| k.starts_with("user.correction:"))
        .cloned()
        .collect()
}

#[test]
fn the_same_correction_in_three_sessions_is_proposed_in_the_users_words() {
    let w = World::new();
    let id = "user.correction:use-pnpm-not-npm";
    said(&w, "a", 1, json!({ "message": "Use pnpm, not npm." }));
    let b = "please use `pnpm` instead of npm. Then run the build";
    said(&w, "b", 2, json!({ "message": b }));
    w.run(w.day(2) + 1);
    assert_eq!(corrections(&w), [id]);
    // Seen, but not worth a row yet.
    assert_eq!(row(&w.store.view(P).unwrap(), id), Value::Null);
    said(
        &w,
        "c",
        3,
        json!({ "message": "no, use pnpm rather than npm" }),
    );
    w.run(w.day(3) + 1);
    assert_eq!(w.state(id), "proposed");
    let shown = row(&w.store.view(P).unwrap(), id);
    assert_eq!(
        shown["say"],
        "You asked for the same thing in several sessions: “use pnpm rather than npm”."
    );
    assert_eq!(shown["recommended"], "file");
    assert_eq!(shown["places"], json!(["prompt", "file"]));

    let rule = w.store.approve(P, id, &Approve::default()).unwrap();
    assert_eq!(rule["message"], "use pnpm rather than npm");
    assert_eq!(rule["tier"], "file");
}

#[test]
fn a_finding_carries_the_words_and_the_tier_its_rule_would_have() {
    let w = World::new();
    ledger(
        &w,
        6,
        &[
            ("ship.unreviewed", "proposed", vec![0, 1, 2]),
            (GATE, "proposed", vec![0, 1, 2]),
            ("plan.horizontal", "report", vec![0, 1, 2]),
        ],
    );
    for id in ["ship.unreviewed", GATE] {
        let shown = row(&w.store.view(P).unwrap(), id);
        assert_eq!(shown["tier"], shown["recommended"], "{id}");
        let rule = w.store.approve(P, id, &Approve::default()).unwrap();
        assert_eq!(rule["message"], shown["ruleText"], "{id}");
        assert_eq!(rule["tier"], shown["tier"], "{id}");
        // Its rule stands: there is nothing left to approve.
        let shown = row(&w.store.view(P).unwrap(), id);
        assert_eq!(
            (&shown["ruleText"], &shown["tier"]),
            (&Value::Null, &Value::Null)
        );
    }
    let gate = &users_rules(&w)[1]["message"];
    assert!(gate.as_str().unwrap().contains("The graphify-first gate"));
    let shown = row(&w.store.view(P).unwrap(), "plan.horizontal");
    assert_eq!(
        (&shown["ruleText"], &shown["tier"]),
        (&Value::Null, &Value::Null)
    );
}

#[test]
fn an_approval_holds_only_for_the_words_that_were_shown() {
    let w = World::new();
    let id = "user.correction:use-pnpm-not-npm";
    for (n, words) in [
        "Use pnpm, not npm.",
        "use pnpm, not npm",
        "use pnpm not npm",
    ]
    .iter()
    .enumerate()
    {
        said(
            &w,
            &format!("s{n}"),
            n as i64 + 1,
            json!({ "message": words }),
        );
    }
    w.run(w.day(3) + 1);
    let shown = row(&w.store.view(P).unwrap(), id)["ruleText"].clone();
    assert_eq!(shown, "use pnpm not npm");

    // The user says it again in other words while the card is open.
    said(
        &w,
        "s4",
        4,
        json!({ "message": "use pnpm rather than npm" }),
    );
    w.run(w.day(4) + 1);
    let click = |body: Value| {
        let reply = routes::post_findings(&w.store, None, body.to_string().as_bytes());
        let body: Value = serde_json::from_slice(&reply.body).unwrap();
        (reply.status, body)
    };
    let approve = |text: &Value| json!({ "projectId": P, "id": id, "action": "approve", "tier": "prompt", "ruleText": text });
    let (status, body) = click(approve(&shown));
    assert_eq!(status, 409);
    assert_eq!(
        body["error"],
        "The rule's text changed after it was shown. Read the new text and approve again."
    );
    assert!(users_rules(&w).is_empty());
    assert_eq!(w.state(id), "proposed");
    // What is no text was not read by anyone.
    assert_eq!(click(approve(&json!(7))).0, 409);

    // Words of the user's own are held to the same: nothing is cut unseen.
    let long = "x".repeat(1300);
    let mut own = approve(&json!(long));
    own["message"] = json!(long);
    assert_eq!(click(own).0, 409);
    assert!(users_rules(&w).is_empty());

    let now = row(&w.store.view(P).unwrap(), id)["ruleText"].clone();
    let (status, body) = click(approve(&now));
    assert_eq!((status, &body["rule"]["message"]), (200, &now));
    assert_eq!(now, "use pnpm rather than npm");
}

#[test]
fn a_users_own_words_about_a_gate_are_kept_as_they_are() {
    let w = World::new();
    ledger(&w, 6, &[(GATE, "proposed", vec![0, 1, 2])]);
    let own = "One of MARVIN's gates stopped you: change the call, not the words.";
    // A last line break is nothing the user could see.
    let body = json!({
        "projectId": P, "id": GATE, "action": "approve", "message": format!("{own}\n"),
        "ruleText": format!("{own}\n"),
    });
    let reply = routes::post_findings(&w.store, None, body.to_string().as_bytes());
    let body: Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!((reply.status, &body["error"]), (200, &Value::Null));
    assert_eq!(body["rule"]["message"], own);
}

#[test]
fn a_rule_is_only_made_firmer() {
    let tiers = |place: &str| {
        let w = World::new();
        ledger(
            &w,
            6,
            &[
                ("skill.bypassed:deploy", "proposed", vec![0, 1, 2]),
                ("turn.stalled", "proposed", vec![0, 1, 2]),
            ],
        );
        let options = Approve {
            tier: Some(place),
            ..Approve::default()
        };
        for id in ["skill.bypassed:deploy", "turn.stalled"] {
            w.store.approve(P, id, &options).unwrap();
        }
        // MARVIN sees the call this rule is about, so it can remind.
        let firmer = w.store.escalate(P, "skill.bypassed:deploy").unwrap();
        assert_eq!(firmer["tier"], "nudge", "{place}");
        // Nothing shows it when the other is broken: it stays where it works.
        assert_eq!(
            why(w.store.escalate(P, "turn.stalled")),
            "MARVIN cannot see when this rule is broken, so it can only be advice",
            "{place}"
        );
        assert_eq!(w.store.rules()[1]["tier"], place);
    };
    tiers("file");
    tiers("prompt");
}

#[test]
fn only_what_the_user_typed_and_meant_for_good_is_a_correction() {
    let w = World::new();
    let say = |i: usize, record: Value| said(&w, &format!("s{i}"), 1, record);
    let long = format!(
        "Never edit the generated files. {}",
        "More words. ".repeat(30)
    );
    for (i, message) in [
        "[scheduled wakeup] never edit the generated files",
        "[queued 2m ago] never edit the generated files",
        "Supervisor: never edit the generated files",
        "```\nnever edit the generated files\n```",
        "don't do that now",
        "never mind",
        "do not touch this file",
        "is it true that you should never edit the generated files?",
        "never use the token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        long.as_str(),
    ]
    .iter()
    .enumerate()
    {
        say(i, json!({ "message": message }));
    }
    let words = "Never edit the generated files";
    say(20, json!({ "message": words, "author": "supervisor" }));
    say(21, json!({ "message": words, "author": "external" }));
    w.run(w.day(2));
    assert_eq!(corrections(&w), [] as [&str; 0]);
    // The same words, typed.
    say(22, json!({ "message": words }));
    w.run(w.day(2) + 1);
    assert_eq!(
        corrections(&w),
        ["user.correction:never-edit-the-generated-files"]
    );
}

// ---- where a rule works ----------------------------------------------------

#[test]
fn every_finding_says_where_its_rule_can_work_in_plain_words() {
    let w = World::new();
    w.three_bad();
    let view = w.store.view(P).unwrap();
    let ship = row(&view, "ship.unreviewed");
    assert_eq!(ship["places"], json!(["prompt", "nudge", "deny", "file"]));
    assert_eq!(ship["recommended"], "deny");
    let graph = row(&view, "graph.first.skipped");
    // Nothing lifts it, so it cannot stop a call.
    assert_eq!(graph["places"], json!(["prompt", "nudge", "file"]));
    let report = row(&view, "cache.recreated");
    assert_eq!(report["places"], json!([]));
    assert_eq!(report["aboutMarvin"], true);
    assert!(!report["advice"].as_str().unwrap().is_empty());

    // Every kind has a sentence, and no sentence has an internal name in it.
    let t = texts::get();
    let plain = |id: &str| {
        let say = t.say[id].as_str().unwrap_or_default();
        assert!(say.ends_with(['.', '”']), "{id}: {say}");
        for word in ["graph.", "TodoWrite", "scope-met", "deny", "tier", "ADR-"] {
            assert!(!say.contains(word), "{id}: {say}");
        }
    };
    for kind in &t.kinds {
        plain(kind);
        if t.polarity[kind] == "failure" && !t.templates[kind].is_object() {
            assert!(t.advice[kind].is_string(), "{kind}");
        }
    }
    marvin_practice::BUILTIN_RULE_IDS
        .iter()
        .for_each(|i| plain(i));
    let rules = view["rules"].as_array().unwrap();
    let gate = rules.iter().find(|r| r["id"] == "builtin:ship-review");
    assert!(gate.unwrap()["say"].is_string());
}

fn own(when: Value, skills: Value, tier: Option<&str>) -> OwnRule {
    OwnRule {
        text: "Never edit generated files in src/gen.".into(),
        title: None,
        when,
        check: json!({ "skills": skills }),
        tier: tier.map(str::to_string),
        brake: None,
        global: false,
    }
}

/// What the accepted rules say about one call: the refusal and the reminders.
fn judge(w: &World, tool: &str, input: Value, skills: &[&str]) -> (Option<Said>, usize) {
    let ran = |s: &str| skills.contains(&s);
    let ctx = marvin_practice::RuleCtx {
        project_id: P,
        tool_name: tool,
        input: &input,
        counters: [
            ("sourceFilesRead", 0.0),
            ("graphCallCount", 0.0),
            ("novelFilesSinceGraph", 0.0),
            ("editedFiles", 0.0),
        ],
        has_skill_run: &ran,
        boundary_hit: &|| false,
        commit_files: &|| Some(vec!["db/001.sql".into()]),
        areas: &|| None,
        measure: false,
    };
    let out = w.store.rules.evaluate(&ctx, &mut Spoken::default());
    (out.deny, out.nudges.len())
}

fn retired<'a>() -> RulePatch<'a> {
    RulePatch {
        status: Some("retired"),
        ..RulePatch::default()
    }
}

#[test]
fn an_own_rule_watches_what_the_form_says() {
    let w = World::new();
    let make = |when: Value, skills: Value, tier: Option<&str>| {
        w.store
            .create_own_rule(P, &own(when, skills, tier))
            .unwrap()
    };
    let drop = |rule: Value| {
        w.store
            .update_rule(rule["id"].as_str().unwrap(), &retired())
            .unwrap()
    };
    let hits = |tool: &str, input: Value| {
        let (deny, nudges) = judge(&w, tool, input, &[]);
        usize::from(deny.is_some()) + nudges
    };

    let when = json!({ "on": "edit", "paths": ["src/gen/**"] });
    let rule = make(when.clone(), json!([]), None);
    // What can be checked is a stop; with nothing to lift it, twice a turn.
    assert_eq!(
        (&rule["tier"], &rule["brake"]),
        (&json!("deny"), &json!("twice"))
    );
    assert_eq!(
        rule["whenText"],
        "When a file matching src/gen/** is edited."
    );
    // Kept, so that the form can be opened again.
    assert_eq!(rule["form"]["when"], when);
    let file = |p: &str| json!({ "file_path": p });
    assert_eq!(hits("Edit", file("/p/src/gen/a.rs")), 1);
    let in_tab = "/p/.marvin/worktrees/tab-a/src/gen/deep/a.rs";
    assert_eq!(hits("Write", file(in_tab)), 1);
    assert_eq!(hits("Edit", file("/p/src/general/a.rs")), 0);
    assert_eq!(hits("Read", file("/p/src/gen/a.rs")), 0);
    drop(rule);

    let when = json!({ "on": "command", "command": "npm install" });
    let rule = make(when, json!([]), Some("nudge"));
    let run = |c: &str| json!({ "command": c });
    assert_eq!(hits("Bash", run("cd app &&  npm   install left-pad")), 1);
    assert_eq!(hits("Bash", run("pnpm install")), 0);
    assert_eq!(hits("Bash", run("npm installer")), 0);
    drop(rule);

    // A commit of certain files, stopped until the skill ran.
    let when = json!({ "on": "commit", "paths": ["db/**"] });
    let rule = make(when, json!(["db-check"]), None);
    assert_eq!(
        (&rule["tier"], &rule["brake"]),
        (&json!("deny"), &json!("always"))
    );
    let commit = || run("git commit -m x");
    assert!(judge(&w, "Bash", commit(), &[]).0.is_some());
    assert!(judge(&w, "Bash", commit(), &["db-check"]).0.is_none());
    drop(rule);

    let rule = make(json!({ "on": "always" }), json!([]), None);
    assert_eq!(rule["tier"], "prompt");
    let block = w.store.rules.prompt_block(P);
    assert!(block.contains("Never edit generated files"), "{block}");
}

#[test]
fn the_form_refuses_what_could_hang_or_never_pass() {
    let w = World::new();
    let refuse = |when: Value, tier: Option<&str>| {
        why(w.store.create_own_rule(P, &own(when, json!([]), tier)))
    };
    let gen_edit = json!({ "on": "edit", "paths": ["src/gen/**"] });
    let mut forever = own(gen_edit, json!([]), Some("deny"));
    forever.brake = Some("always".into());
    assert!(why(w.store.create_own_rule(P, &forever)).contains("a way to pass"));
    assert!(refuse(json!({ "on": "always" }), Some("nudge")).contains("no moment"));
    assert!(refuse(json!({ "on": "edit" }), None).contains("path"));
    assert!(refuse(json!({ "on": "command" }), None).contains("command"));
    let long = "a".repeat(201);
    for pattern in [
        r"(a+)+\1$",
        r"(?=x)y",
        "(",
        long.as_str(),
        r"((a{500}){500}){500}",
    ] {
        let said = refuse(json!({ "on": "command", "pattern": pattern }), None);
        assert!(said.contains("pattern"), "{said}");
    }
    assert!(refuse(json!({ "on": "moon" }), None).contains("what to watch"));
    let always = || own(json!({ "on": "always" }), json!([]), None);
    let mut empty = always();
    empty.text = "  ".into();
    assert!(why(w.store.create_own_rule(P, &empty)).contains("sentence"));
    assert!(w.store.rules().is_empty());

    w.store.create_own_rule(P, &always()).unwrap();
    assert!(refuse(json!({ "on": "always" }), None).contains("already"));
}

// ---- a line in the project's rules -----------------------------------------

const LINE: &str = "Never edit generated files in src/gen.";

#[test]
fn a_line_goes_into_one_section_once_and_comes_out_again() {
    let w = World::new();
    let dir = w.work(P);
    let agents = dir.join("AGENTS.md");
    let show = |text: &str, remove: bool| project_line::preview(&dir, text, None, remove).unwrap();
    let shown = show(LINE, false);
    assert_eq!(shown["file"], "AGENTS.md");
    assert_eq!(shown["exists"], false);
    // Nothing is written by the engine.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

    let theirs = "# Our rules\n\n- Be kind.\n";
    fs::write(&agents, theirs).unwrap();
    let shown = show(LINE, false);
    assert_eq!(shown["before"], theirs);
    assert!(shown["mtime"].is_number());
    let after = shown["after"].as_str().unwrap();
    assert!(after.starts_with(&format!("{theirs}\n<!-- marvin:practice:start -->\n")));
    assert!(after.ends_with(&format!("\n- {LINE}\n<!-- marvin:practice:end -->\n")));

    fs::write(&agents, after).unwrap();
    assert_eq!(project_line::holds(&dir, LINE), Some("AGENTS.md"));
    // The same line in other spacing is there already; a second one joins it.
    let again = show("never edit  generated files in src/gen", false);
    assert_eq!(again["already"], true);
    assert_eq!(again["after"], again["before"]);
    let second = show("Use pnpm, not npm", false);
    let two = second["after"].as_str().unwrap();
    assert_eq!(two.matches("marvin:practice:start").count(), 1);
    assert!(two.contains(&format!("- {LINE}\n- Use pnpm, not npm\n")));

    // Out again: the last line takes the section with it.
    fs::write(&agents, two).unwrap();
    let out = show(LINE, true);
    let one = out["after"].as_str().unwrap();
    assert!(!one.contains(LINE) && one.contains("Use pnpm"));
    fs::write(&agents, one).unwrap();
    assert_eq!(show("Use pnpm, not npm", true)["after"], theirs);
}

#[test]
fn a_line_the_user_wrote_themselves_is_not_added_and_not_removed() {
    let w = World::new();
    let dir = w.work(P);
    let theirs = format!("# Rules\r\n\r\n- {LINE}\r\n");
    fs::write(dir.join("CLAUDE.md"), &theirs).unwrap();
    let shown = project_line::preview(&dir, LINE, None, false).unwrap();
    assert_eq!(shown["file"], "CLAUDE.md");
    assert_eq!(shown["already"], true);
    let out = project_line::preview(&dir, LINE, None, true).unwrap();
    assert_eq!(out["after"], theirs);
    // Line ends stay as the file has them.
    let more = project_line::preview(&dir, "Be brief", None, false).unwrap();
    let after = more["after"].as_str().unwrap();
    assert!(!after.replace("\r\n", "").contains('\n'));
}

#[test]
fn a_line_stays_inside_the_project_and_is_one_line() {
    let w = World::new();
    let dir = w.work(P);
    let outside = w.root().join("outside.md");
    fs::write(&outside, "theirs\n").unwrap();
    let agents = dir.join("AGENTS.md");
    std::os::unix::fs::symlink(&outside, &agents).unwrap();
    assert!(project_line::preview(&dir, LINE, Some("AGENTS.md"), false).is_err());
    assert!(project_line::preview(&dir, LINE, Some("../outside.md"), false).is_err());
    fs::remove_file(&agents).unwrap();
    assert!(project_line::preview(&dir, " \n ", None, false).is_err());
    let forged = "One\n<!-- marvin:practice:end -->\n# two";
    let shown = project_line::preview(&dir, forged, None, false).unwrap();
    assert_eq!(shown["line"], "One marvin:practice:end # two");
}

#[test]
fn a_line_in_the_repository_is_never_a_gate() {
    let w = World::new();
    let dir = w.work(P);
    let shown = project_line::preview(&dir, LINE, None, false).unwrap();
    fs::write(dir.join("AGENTS.md"), shown["after"].as_str().unwrap()).unwrap();
    let call = || json!({ "file_path": "/p/src/gen/a.rs" });
    assert_eq!(judge(&w, "Edit", call(), &[]), (None, 0));

    // Nor is an accepted rule whose place is the file.
    let when = json!({ "on": "edit", "paths": ["src/gen/**"] });
    let spec = own(when, json!([]), Some("file"));
    let rule = w.store.create_own_rule(P, &spec).unwrap();
    assert_eq!(rule["tier"], "file");
    assert_eq!(judge(&w, "Edit", call(), &[]), (None, 0));
    assert_eq!(w.store.rules.prompt_block(P), "");
    let view = w.store.view(P).unwrap();
    let rules = view["rules"].as_array().unwrap();
    let shown = rules.iter().find(|r| r["id"] == rule["id"]).unwrap();
    assert_eq!(shown["inFile"], "AGENTS.md");
}

// ---- try it first -----------------------------------------------------------

#[test]
fn a_try_counts_what_a_rule_would_have_done_and_writes_nothing() {
    let w = World::new();
    let now = w.day(29);
    let gen_edit = |n: usize| edit(&format!("/p/src/gen/f{n}.rs"));
    let two_turns = vec![vec![gen_edit(1), gen_edit(2)], vec![gen_edit(3)]];
    w.put("a", &session(two_turns), w.day(20));
    w.put("b", &session(vec![vec![gen_edit(4)]]), w.day(21));
    let other = vec![vec![edit("/p/src/main.rs")]];
    w.put("c", &session(other), w.day(22));
    w.put("old", &session(vec![vec![gen_edit(5)]]), now - 31 * DAY);
    let rule = json!({ "trigger": {
        "tool": "^(Edit|Write)$", "field": "file_path", "pattern": "(?:^|/)src/gen/" } });
    let out = w.store.try_rule(P, &rule, now, &|| true).unwrap();
    // Once a turn, as it would speak.
    assert_eq!(out["fired"], 3);
    assert_eq!(out["sessions"], 2);
    assert_eq!(out["read"], 3);
    assert_eq!(out["complete"], true);
    assert_eq!(out["examples"][0]["what"], "/p/src/gen/f4.rs");
    assert!(!w.store.dir().exists(), "a try leaves nothing behind");

    // Cancelled before the second session.
    let left = std::cell::Cell::new(2);
    let go_on = || {
        left.set(left.get() - 1);
        left.get() >= 0
    };
    let out = w.store.try_rule(P, &rule, now, &go_on).unwrap();
    assert_eq!(out["complete"], false);
    assert!(out["read"].as_u64().unwrap() < 3);
}

#[test]
fn a_try_masks_secrets_and_knows_the_skill_that_lifts_a_rule() {
    let w = World::new();
    let push = || {
        bash(
            "curl -H 'Authorization: Bearer ghp_abcdefghijklmnopqrstuvwxyz0123456789' x && git push",
        )
    };
    w.put("a", &session(vec![vec![push()]]), w.day(20));
    let checked = vec![vec![skill("ship-check"), push()]];
    w.put("b", &session(checked), w.day(21));
    let tried = |skills: Value| {
        let when = json!({ "on": "command", "command": "git push" });
        let rule = marvin_practice_loop::own::build(&own(when, skills, None)).unwrap();
        w.store.try_rule(P, &rule, w.day(22), &|| true).unwrap()
    };
    let out = tried(json!([]));
    assert_eq!(out["fired"], 2);
    assert!(!out.to_string().contains("ghp_"), "{out}");
    assert_eq!(tried(json!(["ship-check"]))["fired"], 1);
}

#[test]
fn the_routes_try_preview_and_create() {
    let w = World::new();
    let status = |r: marvin_files::reply::Reply| {
        (r.status, serde_json::from_slice::<Value>(&r.body).unwrap())
    };
    let own = json!({ "text": LINE, "when": { "on": "edit", "paths": ["src/gen/**"] } });
    let body = json!({ "projectId": P, "own": own }).to_string();
    let (code, out) = status(routes::post_try(&w.store, None, body.as_bytes(), &|| true));
    assert_eq!(
        (code, &out["fired"], &out["days"]),
        (200, &json!(0), &json!(30))
    );
    let line = json!({ "projectId": P, "text": LINE }).to_string();
    let (code, out) = status(routes::post_line(&w.store, None, line.as_bytes()));
    assert_eq!((code, &out["file"]), (200, &json!("AGENTS.md")));
    let (code, out) = status(routes::post_rules(&w.store, None, body.as_bytes()));
    assert_eq!((code, &out["rule"]["tier"]), (200, &json!("deny")));
    let bad = json!({ "projectId": P, "own": { "text": LINE, "when": { "on": "edit" } } });
    let (code, out) = status(routes::post_rules(
        &w.store,
        None,
        bad.to_string().as_bytes(),
    ));
    assert_eq!((code, &out["ok"]), (400, &json!(false)));
}

// ---- the rules file ----------------------------------------------------------

#[test]
fn a_damaged_rules_file_is_kept_and_the_view_says_so() {
    let w = World::new();
    let rule = own(json!({ "on": "always" }), json!([]), None);
    w.store.create_own_rule(P, &rule).unwrap();
    assert!(w.store.view(P).unwrap()["rulesKept"].is_null());
    let path = w.store.dir().join("rules.json");
    for broken in ["{\"version\": 1, \"rules\": [{", "{\"version\": 1}"] {
        fs::write(&path, broken).unwrap();
        let kept = w.store.view(P).unwrap()["rulesKept"].clone();
        let file = kept["file"].as_str().unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), broken);
        // Still said on the next look, until the file is gone.
        assert_eq!(w.store.view(P).unwrap()["rulesKept"]["file"], file);
        fs::remove_file(file).unwrap();
        assert!(w.store.view(P).unwrap()["rulesKept"].is_null());
    }
}

#[test]
fn a_rules_file_that_cannot_be_read_is_left_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let w = World::new();
    let rule = own(json!({ "on": "always" }), json!([]), None);
    w.store.create_own_rule(P, &rule).unwrap();
    let path = w.store.dir().join("rules.json");
    let before = fs::read_to_string(&path).unwrap();
    let mode = |m: u32| fs::set_permissions(&path, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    let view = w.store.view(P).unwrap();
    let created = w.store.create_own_rule(P, &rule);
    mode(0o600);
    assert!(view["rulesUnreadable"].is_string());
    assert!(created.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), before);
}
